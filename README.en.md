```text
██╗   ██╗██████╗ ████████╗
██║   ██║██╔══██╗╚══██╔══╝
██║   ██║██████╔╝   ██║
╚██╗ ██╔╝██╔══██╗   ██║
 ╚████╔╝ ██║  ██║   ██║
  ╚═══╝  ╚═╝  ╚═╝   ╚═╝
```

# VRT Connect

<img src="assets/vrt-logo.png" alt="VRT Connect" width="720">

**BEYOND THE INTERFACE**

[Русский](README.md) | **English**

[![Version](https://img.shields.io/badge/version-0.1.0--alpha.5-52D8C5?style=flat-square&labelColor=070809)](CHANGELOG.md)
[![Platform](https://img.shields.io/badge/platform-Windows%2011%20x64-52D8C5?style=flat-square&labelColor=070809)](#requirements)
[![Rust](https://img.shields.io/badge/Rust-1.85%2B-52D8C5?style=flat-square&labelColor=070809)](#build-from-source)
[![License](https://img.shields.io/badge/license-GPL--3.0--or--later-52D8C5?style=flat-square&labelColor=070809)](LICENSE)

> A lightweight, native Rust VPN client with terminal UI, system-wide TUN and per-application split tunneling.

**Public alpha `v0.1.0-alpha.5`.** Windows 11 x64 only. Read [Alpha limitations](#alpha-limitations) before connecting.

---

## Overview

VRT Connect is a native Windows VPN and proxy client developed by **Vector Runtime Technologies**. It is terminal-first: a Ratatui interface and a scriptable CLI share the same typed configuration, subscription engine, core orchestration, Windows networking and metrics code. There is no Electron shell, no embedded browser and no bundled account.

Network cores are external, unmodified binaries. sing-box and Xray-core are discovered under `cores/<name>/<version>/` or configured with absolute paths. System-wide TUN is implemented with Wintun through a minimal privileged Windows service; the terminal UI and all business logic stay unprivileged.

The design is deliberately restrained: ASCII identity, functional screens, no decorative animation and no synthetic data. When a metric or capability is unavailable, VRT reports `N/A` or an explicit error.

## Features

| Area | What VRT Connect does |
| --- | --- |
| Native client | Rust workspace, single `vrt.exe`, no runtime or webview dependency |
| Terminal UI | Ratatui interface with seven screens, keyboard and mouse, `F1` shortcut help |
| Network cores | sing-box and Xray-core orchestration, health tracking, graceful shutdown |
| System-wide TUN | Wintun adapter owned by the VRT Windows service, transactional routes and DNS, rollback on exit or crash |
| Split tunneling | Per-application `DIRECT`, `TUNNEL` and `BLOCK` actions, include or exclude mode, exact executable paths |
| Subscription import | VLESS, VMess, Trojan, Shadowsocks, Hysteria2 and TUIC URIs; base64 lists; Xray JSON; sing-box JSON; Clash/Mihomo YAML; plain lists |
| Traffic monitoring | Real-time counters, active connections, memory, uptime and TCP latency where the core exposes them |
| Themes | Seven built-in palettes, plus user themes from JSON |
| Localization | English and Russian interface, switchable in Settings |
| CLI | Import, subscribe, refresh, profiles, run, split validation, route and process diagnostics, TUN preflight; `--json` output without credentials |

### Protocols

The profile model covers VLESS, VMess, Trojan, Shadowsocks, Hysteria2, TUIC, SOCKS5, HTTP and WireGuard, with TLS, REALITY, WebSocket, gRPC, XHTTP, HTTPUpgrade and TCP transports.

- **sing-box** handles every protocol in the model and is the only core used for TUN and split tunneling.
- **Xray-core** handles VLESS, VMess, Trojan, Shadowsocks, SOCKS5 and HTTP in local proxy mode. Hysteria2, TUIC, WireGuard and QUIC transport are sing-box only.

**Verified in this alpha:** VLESS and Hysteria2 against real servers. Automated tests exercise real sing-box and Xray binaries on loopback. Other protocols are implemented in the import and configuration layer but have not received the same live verification. Treat them as alpha functionality and validate your own profiles.

### Traffic and metrics

sing-box exposes metrics through its Clash API; Xray uses its stats API. Counters, active connections, memory and per-connection detail therefore depend on the selected core and session. VRT never fills missing values with invented numbers: unavailable data renders as `N/A`, and unavailable connections lists stay empty with an explicit notice. TCP latency is the result of the last requested probe.

### Themes and localization

Built-in themes: `VRT Default` (brand teal `#52D8C5`), `CRT Phosphor`, `Morpheus`, `Blackhole`, `Violet`, `Amber` and `Monochrome`. User themes are JSON files under `%LOCALAPPDATA%\VRT\VRTConnect\data\themes\`; an invalid theme falls back to the default without changing the active selection silently.

The interface ships in English and Russian. All user-facing strings live in the translation tables.

## Requirements

- Windows 11 x64, version 22H2 or newer.
- For TUN and split tunneling: administrator rights once, to install the `VRTConnectTunnel` service, plus the signed Wintun driver loaded by sing-box.
- For local proxy mode: no administrator rights.
- Official sing-box or Xray-core binaries. The release archive already contains verified copies.

## Installation

### Windows installer

The native Inno Setup installer places VRT Connect in `Program Files\VRT Connect`, registers the `VRTConnectTunnel` service, creates Start menu shortcuts and an optional common desktop shortcut, supports English and Russian, and can launch the client after installation. Shortcuts start the client through `conhost.exe` in a separate classic window with the VRT icon and title. The common shortcut is also correct when UAC elevates another administrator: it is not tied to the elevating user's profile. After a verified installation, a personal portable shortcut is moved to `%LOCALAPPDATA%\Programs\VRTConnect-backup`, leaving one common desktop shortcut.

The installer requires VRT Connect to be closed and its tunnel inactive; it **does not stop** the client or service automatically and never starts the VPN. Stale, disabled `vrt-*` adapters are not treated as an active tunnel: the check only counts adapters in the `Up` state, a route journal and client processes in the interactive session. User data lives in `%LOCALAPPDATA%\VRT\VRTConnect\data` and is preserved on upgrade and uninstall. The legacy `%LOCALAPPDATA%\VRTConnect` tree is used only while the new root has no data.

Build the installer with:

```powershell
.\scripts\Build-Installer.ps1
```

Output: `dist\installer\VRT-Connect-Setup-x64.exe`. Inno Setup 6.7 or newer is required.

The portable archive is built from the same payload:

```powershell
.\scripts\Build-Portable.ps1
```

Output: `dist\portable\vrt-0.1.0-alpha.5-windows-x64.zip` and `SHA256SUMS.txt`.

The installer is not Authenticode-signed: UAC and SmartScreen may warn about an unknown publisher. Verify the SHA-256 before running it.

### Release archive

1. Download `vrt-0.1.0-alpha.5-windows-x64.zip` and `SHA256SUMS.txt` from [Releases](https://github.com/xeyej123/vrt-connect/releases).
2. Verify the archive:

   ```powershell
   Get-FileHash .\vrt-0.1.0-alpha.5-windows-x64.zip -Algorithm SHA256
   ```

   The hash must match the value in `SHA256SUMS.txt`.

3. Extract the archive to a directory you control, for example `C:\VRTConnect`.
4. Run `vrt.exe` from that directory.

The archive layout is:

```text
vrt-0.1.0-alpha.5-windows-x64\
  vrt.exe
  cores\
    sing-box\1.14.5\sing-box.exe
    xray\26.11.9\xray.exe
    xray\26.11.9\geoip.dat
    xray\26.11.9\geosite.dat
  wintun\wintun.dll
  assets\
    vrt.ico  vrt-logo.png  ascii\vrt.txt
  scripts\
    Install-VrtTunService.ps1
    Install-VrtFromSetup.ps1
    Uninstall-VrtTunService.ps1
  docs\
  licenses\
  README.md  README.en.md  CHANGELOG.md  SECURITY.md  AGENTS.md
  LICENSE  THIRD-PARTY-NOTICES.md
  SHA256SUMS.txt
```

The alpha binaries are not Authenticode-signed. Windows SmartScreen may warn about an unknown publisher. Verify the SHA-256 before running.

### Install the TUN service (optional, once)

Local proxy mode works without elevation. Full TUN and split tunneling require the service. Open an elevated PowerShell in the extracted directory:

```powershell
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
.\scripts\Install-VrtTunService.ps1 `
  -Binary .\vrt.exe `
  -Sha256 (Get-FileHash .\vrt.exe -Algorithm SHA256).Hash `
  -SingBox .\cores\sing-box\1.14.5\sing-box.exe `
  -SingBoxSha256 (Get-FileHash .\cores\sing-box\1.14.5\sing-box.exe -Algorithm SHA256).Hash `
  -OwnerSid $sid
```

The installer validates both hashes, creates `C:\Program Files\VRT Connect Service` with an administrator/SYSTEM-only ACL, installs the service and starts it. The TUI later starts the service through SCM when needed; it does not execute arbitrary commands through the service.

## Quick start

1. Start `vrt.exe`. The Ratatui interface opens on the Dashboard.
2. Open **Subscriptions**, press `A`, and paste an HTTP or HTTPS subscription URL. The URL is masked in the interface and never written to logs. Alternatively import a local file with `vrt import <file>`.
3. Open **Profiles** and press `Enter` on a server.
4. Return to **Dashboard** and press `Enter` or `C` to connect. On Windows the TUI defaults to full TUN; press `M` to switch to explicit local proxy mode.
5. Press `D` to disconnect. VRT removes only its own adapter, routes and DNS entries.

Local mode listens on `127.0.0.1:2080` (SOCKS) and `127.0.0.1:2081` (HTTP). Ports, DNS mode, IPv6, MTU, theme and language are configurable in **Settings**. VRT does not change the Windows system proxy automatically in this alpha.

## CLI

```text
vrt                         Interactive TUI
vrt import <file>           Import profiles from a local subscription file
vrt subscribe               Read a subscription URL from stdin and save it
vrt refresh <id>            Refresh a subscription, keeping the last good copy on error
vrt profiles [--json]       List stored profiles and selection numbers
vrt run <n> [--tun] [--route <ip>]...
                            Run a profile until Ctrl+C
vrt check-split <n>         Validate split configuration with sing-box check
vrt routes [<ip>|--all]     Inspect the Windows route table or best interface
vrt apps                    List running applications visible to VRT
vrt app-tree <pid>          Show verifiable Windows process ancestry
vrt tun-preflight           Read network preflight diagnostics from the service
```

Global options: `--data-dir <path>` selects an alternate storage root; `--json` emits one machine-readable object per event. JSON output is redacted and never contains UUIDs, passwords, tokens, private keys or subscription URLs.

## Split tunneling

Split rules are evaluated in order and match the full path of the executable that owns the socket:

- `DIRECT` sends matching traffic outside the tunnel.
- `TUNNEL` sends matching traffic through the active profile.
- `BLOCK` rejects matching traffic.

`Tunnel by default` (exclude) sends unmatched traffic through the VPN. `Tunnel matches only` (include) sends unmatched traffic directly. Rules require TUN mode and a drive-qualified `.exe` path; a bare image name never matches.

**Known limitation:** parent-process matching is not implemented. sing-box matches the socket owner's image path and has no parent-chain predicate. VRT rejects rules with `include_children` instead of pretending to support them. A shared runtime such as `java.exe` or `javaw.exe` cannot be safely routed as a Minecraft descendant with this backend; use exact executable paths and expect the limitation.

## Security model

- The TUI, CLI, parsers and configuration logic run unprivileged.
- Privileged operations go through the `VRTConnectTunnel` Windows service over a typed, size-limited named pipe. Remote clients are rejected. The service never accepts commands or executable paths from the client.
- Core configurations containing secrets are passed to sing-box or Xray over stdin after the process is placed in a Job Object. Temporary profile files are not written for managed launches.
- Profiles that disable TLS certificate verification are rejected.
- Routes and DNS changes are journaled, bound to the created adapter and removed on disconnect, service crash or watchdog rollback. Other VPN clients' adapters and routes are not touched.
- Full TUN installs temporary WFP filters that block DNS outside Wintun, then removes them when the session ends. VRT verifies both address-space halves of each enabled family before activating DNS.
- UUIDs, passwords, subscription tokens and private keys are redacted at serialization boundaries and never included in default JSON output.
- Subscription fetches send the `VRTConnect/<version>` user agent and, only to the subscription origin, a stable random installation identifier in the `x-hwid` header for Remnawave-compatible panels. The identifier is stored under `secrets/` and is not sent after an origin change.

The general kill switch is **not implemented**. Enabling it returns an explicit error; VRT does not simulate one.

## Build from source

Prerequisites:

- Rust 1.85 or newer with the MSVC toolchain (tested with Rust 1.100).
- Visual Studio Build Tools 2022 with the C++ workload and Windows 11 SDK.
- Windows 11 x64.

```powershell
git clone https://github.com/xeyej123/vrt-connect.git
cd vrt-connect
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release
```

The binary is written to `target\release\vrt.exe`. Place official core binaries under `cores\sing-box\<version>\sing-box.exe` and `cores\xray\<version>\xray.exe`, or set absolute paths in `config.json`.

Official core sources: [SagerNet/sing-box](https://github.com/SagerNet/sing-box/releases) and [XTLS/Xray-core](https://github.com/XTLS/Xray-core/releases). Verify each download against the publisher's SHA-256 before use. Tests that change Windows routes are marked `#[ignore]` and require explicit opt-in under an elevated watchdog.

## Uninstall

1. Disconnect any active session and exit the TUI.
2. In an elevated PowerShell, stop and delete the service, then remove its directory:

   ```powershell
   Stop-Service -Name VRTConnectTunnel -ErrorAction SilentlyContinue
   sc.exe delete VRTConnectTunnel
   Remove-Item 'C:\Program Files\VRT Connect Service' -Recurse -Force
   ```

3. Remove local data and the extracted application:

   ```powershell
   Remove-Item "$env:LOCALAPPDATA\VRT\VRTConnect\data" -Recurse -Force -ErrorAction SilentlyContinue
   Remove-Item "$env:LOCALAPPDATA\VRTConnect" -Recurse -Force -ErrorAction SilentlyContinue
   Remove-Item 'C:\VRTConnect' -Recurse -Force
   ```

If the service is removed while a TUN session is still active, Windows may retain temporary routes. Always disconnect first.

## Alpha limitations

- **No parent-process routing.** `include_children` rules are rejected. Shared Java runtimes cannot be isolated as Minecraft children.
- **No general kill switch.** The request returns an explicit error; there is no fake indicator.
- **No automatic system proxy configuration.** Local mode requires configuring applications manually.
- **TUN is sing-box only.** Xray is used for local proxy profiles.
- **Script-based service installation.** There is no MSI or GUI installer in this alpha.
- **Competing VPNs limit full TUN.** If another product owns or intercepts the default route, VRT refuses full TUN rather than overwriting it. Verification on such hosts remains partial.
- **Metrics depend on the core.** Missing values are `N/A`; Xray exposes fewer details than sing-box.
- **Windows 11 x64 only.** The architecture keeps platform-independent crates separate, but no Linux backend ships yet.
- **Unsigned binaries.** Verify hashes and expect SmartScreen warnings.
- **Alpha stability.** Configuration schema and CLI output may change before 1.0.
- **Not independently audited.** Use at your own risk and comply with your provider's terms and local law.

The living roadmap and verification notes are in [docs/ROADMAP.md](docs/ROADMAP.md), [docs/OFFLINE-TEST.md](docs/OFFLINE-TEST.md) and [docs/DEFENDER-2026-11-27.md](docs/DEFENDER-2026-11-27.md).

## Documentation

- [Architecture and contributor rules](AGENTS.md)
- [Design system](docs/DESIGN-SYSTEM.md)
- [Roadmap and verification status](docs/ROADMAP.md)
- [Installer test plan](docs/INSTALL-TEST.md)
- [Offline TUN test procedure](docs/OFFLINE-TEST.md)
- [Defender false-positive review](docs/DEFENDER-2026-11-27.md)
- [Third-party components](THIRD-PARTY-NOTICES.md)
- [Rust dependency inventory](docs/DEPENDENCIES.md)
- [Security policy](SECURITY.md)
- [Changelog](CHANGELOG.md)
- [Русская документация](README.md)

## License

Copyright (C) 2026 **Vector Runtime Technologies**.

VRT Connect is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version. See [LICENSE](LICENSE).

The release archive also contains unmodified third-party binaries under their own licenses. See [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

VRT Connect is an independent project. It is not affiliated with or endorsed by SagerNet, the sing-box project, XTLS, Xray-core, WireGuard LLC or the Wintun project. Users are responsible for lawful use and for complying with their VPN provider's terms.
