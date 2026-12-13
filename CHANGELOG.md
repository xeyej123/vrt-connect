# Changelog

All notable changes to VRT Connect are documented here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/). This is a pre-1.0 project: minor versions may contain breaking configuration or CLI changes.

## [0.1.0-alpha.9.2] - 2026-12-14

First public Linux Edition release after the independent audit of the port.

### Added

- A dedicated Linux split-tunneling guide (`docs/LINUX_SPLIT_TUNNELING.md`) covering the `A`/`F`/`I`/`P` pickers, APT/Flatpak/Snap resolution, DIRECT/TUNNEL/BLOCK and known limits.
- Release packaging for Linux: DEB, RPM, AppImage, Arch package and a portable archive with the client and both cores, plus `SHA256SUMS`.
- The daemon discovers the highest packaged sing-box version when the unit's default engine path does not exist, so a core upgrade no longer requires editing `vrt-tunnel.service`. Core directory versions are now compared numerically (`1.14.6` is newer than `1.9.0`); lexicographic sorting could silently select an older core.
- Linux tests for Snap launcher names, Flatpak host-path mapping, helper-process rejection, regex escaping and IPv6 route selection.

### Fixed

- A manual path or file-browser symlink to `/snap/bin/<app>` resolved to `/usr/lib/snapd/snapd` because `canonicalize()` followed the launcher symlink. It now resolves to the snap's application path and is stored as `/snap/<name>/current/...`.
- `/snap/bin/<snap>.<app>` selected the snap's default app (or failed) instead of the named app; an undeclared app name now fails explicitly instead of silently routing another binary.
- A file picked inside a Flatpak deployment was stored as the host deployment-hash path, which never appears in `/proc/<pid>/exe`. It now maps to `/app/...`.
- A running Flatpak/Snap helper (`bwrap`, `xdg-dbus-proxy`, …) could be chosen over the application's declared binary. The declared command is authoritative; a live process is used only when it matches or the launcher is opaque.
- The Linux Settings screen showed the Windows **Bypass Local Network** setting and always reported “Could not read network interfaces”, because the adapter detection is Windows-only. The setting and the adapter catalog are no longer shown on Linux; private ranges stay direct.
- Enabling Bypass Local Network in a Linux local-proxy session failed with an unsupported local-network error. The Windows-only detection is no longer called on Linux.
- With IPv6 disabled, Linux still installed IPv6 routes and required an IPv6 route check, so an IPv4-only host could fail to connect. Routes, policy rules and route checks now follow the IPv6 setting; unmarked IPv6 stays dropped by the guard.
- Linux-localised Split text still used the Windows `EXE` wording in one path; the Linux hint is used consistently, and the Windows-only child-process column is not rendered.
- Upgrading the package replaced `/usr/bin/vrt` but left the old daemon process running, so fixes in the service binary only took effect after a manual restart or reboot. The upgrade now reloads systemd and restarts an active `vrt-tunnel.service`; a service the administrator stopped or disabled stays that way.
- The release build's Snap/Flatpak paths are covered by end-to-end TUI tests (application picker, file browser symlink, manual path and persistence after restart).
- The namespace test wrappers now stage the Python fixtures and both cores in `/tmp` before entering the user namespace (a private `750` home directory is not traversable from the namespace) and read complete TCP responses instead of one segment. `test-tun.sh`/`test-split.sh` are executable in git.

## [0.1.0-alpha.9.1] - 2026-12-14

### Added

- Linux Edition restored and ported onto the current shared codebase (Windows alpha.9) instead of the stale `linux/full-port` fork. Linux-only code is isolated behind `cfg(target_os = "linux")`; the TUI, profiles, subscriptions, configuration model, themes and split-rule model stay shared.
- Linux per-application split tunneling: real `/proc` process discovery for `vrt apps` and the TUI picker (races, permissions and kernel threads handled per entry), and DIRECT/TUNNEL/BLOCK compilation into sing-box `process_path` rules. Paths are absolute, case-sensitive and canonicalised, and the kernel's ` (deleted)` marker is stripped so rules survive upgrades.
- Native Linux Split tunneling UI: `A` opens an installed-application catalog built from APT/XDG desktop entries, Flatpak exports and Snap metadata; `F` browses executable files by mode bits; `P` keeps the live process picker. Symlinks, `env`, simple `exec` wrappers, Flatpak sandbox commands and Snap launchers are resolved to the path `/proc/<pid>/exe` reports. Snap rules are stored as `/snap/<name>/current/...` and compiled revision-independently. Launchers that cannot be reduced to one application-specific executable are reported honestly and fall back to the process picker; no `.exe` filters, Windows paths, tray settings or Windows-only hints are shown on Linux.
- Country flags are rendered as real Sixel artwork on Linux and other POSIX terminals when the host answers the DA1/`CSI 16 t` capability queries, with the existing ISO fallback; `VRT_SIXEL` can force or disable the probe.
- `vrt doctor` with PASS/WARN/FAIL checks for the distribution, systemd, the service, the `vrtvpn` group, group membership, socket permissions, TUN, nftables, both cores, DNS backend, IPv4/IPv6, routes, process discovery and the split backend, each with a safe remediation, plus `--json` and a non-zero exit on failures.
- Rootless Debian package builder (`scripts/linux/package-debian.sh`) and Linux/Windows CI workflows. The package ships Xray's `geoip.dat`/`geosite.dat`, without which the generated routing is rejected.
- Runtime test suites for the privileged path: `scripts/linux/test-tun.sh` (TUN, IPv4/IPv6 TCP/UDP, MTU, DNS hijack, domain split, rollback on core/client/daemon failure, foreign nftables preservation) and `scripts/linux/test-split.sh` (real per-process DIRECT/TUNNEL/BLOCK, Include default, IPv6 destinations, multiple instances, restart, two JREs, DNS egress). Both run in CI.
- `Restart=on-failure` for `vrt-tunnel.service` with a start limit, so a crashed daemon is brought back after `ExecStopPost` restores the network.
- Ubuntu 26.10 (glibc 2.44, systemd 261, nftables 1.1.6) as the primary target, verified end to end in a VM; Ubuntu 24.04 LTS regression-tested with the same artifact and documented in `docs/UBUNTU_26_10_COMPATIBILITY.md`.
- `vrt doctor` reports the VRT and glibc versions, checks `systemd-resolved` and `NetworkManager` explicitly, and labels every fix with the requirements it has (root, re-login, service restart).
- Deterministic `DIRECT` peer fixture for the namespace test suites, independent of the Python version.

### Fixed

- Linux TUN dropped the generator's private-range DIRECT exception, so LAN and other local networks became unreachable while connected. The exception is kept by default, matching the Windows Edition.
- Rollback refused to remove its own nftables table on nftables versions that omit table comments from JSON (before 1.0.9, e.g. Ubuntu 22.04), which left the tunnel unable to disconnect. It now falls back to the text listing.
- Linux started the Windows notification-area icon on every launch and reported it unavailable. It is no longer attempted outside Windows.
- Linux installations never added the user to the `vrtvpn` group, so the service was active but the client could not open the control socket. The installer now adds the installing user and the diagnosis explains the required re-login.
- `vrt apps` and the application picker failed on Linux with a Windows-only process API error.
- Enabling any application rule made Linux TUN refuse to connect; the IPC protocol now carries split mode, rules and the IPv6 preference.
- `vrt doctor` misreported a stopped service as "not installed" and ignored workspace cores.
- `vrt routes` and the tray hint were advertised on Linux although both are Windows-only.
- Xray proxy sessions failed to start against Xray 26.11.9 because the package did not include its geodata files.

## [0.1.0-alpha.9] - 2026-12-09

### Added

- Windows Terminal integration: the client opens in a dedicated framed Windows Terminal window (`wt -w new --size 120,36 new-tab -p "VRT Connect"`) driven by a self-provisioned fragment profile under `%LOCALAPPDATA%\Microsoft\Windows Terminal\Fragments\VRT\vrt.json`, with the VRT color scheme, Cascadia Code, a hidden scrollbar, a fixed tab title and the VRT icon. The launcher rewrites the fragment only when its content changes and falls back to a classic conhost window when Windows Terminal is unavailable. Setup provisions the fragment, Start Menu and desktop shortcuts point at the launcher, and uninstall removes only the VRT fragment. Global Windows Terminal settings are never modified.
- Extended the builtin theme collection from 7 to 24 palettes: Crimson, Blood Moon, Tangerine, Gold, Acid, Emerald, Matrix, Arctic, Cobalt, Ultraviolet, Magenta, Sakura, Lavender, Copper, Graphite, Ivory and the light Paper theme, each with a full background, surface, text, muted, accent and status palette. All new palettes are contrast-checked, keep DIRECT, TUNNEL and BLOCK apart and leave semantic success, warning and error colors legible; the seven original themes stay untouched. Settings → Theme → Enter opens a theme selector with color swatches, live preview, name search, mouse and scroll support, Enter applying and saving the choice, Esc restoring the previous theme and the current theme marked; Left/Right keeps the quick cycle. The offline preview doubles as a Theme Gallery where every page can be viewed in every theme without starting a network core.
- Proxy latency check: a real HTTP/HTTPS request is measured through an isolated loopback proxy instead of a bare TCP connect. One short-lived core process carries up to 12 profiles, each behind its own `127.0.0.1` SOCKS inbound pinned to that profile's outbound, so nothing touches system routes, the system proxy or the active TUN and a check can run while a VPN session is connected. sing-box and Xray are both used, TCP-carried and UDP transports (including Hysteria2 and TUIC) are measured over the real tunnel, and a UDP round trip is relayed through the same proxy. Settings: check URL, timeout, parallelism, proxy and UDP toggles; `vrt check [numbers] [--url] [--timeout] [--parallel] [--fresh]`. Results are cached in `cache/latency.json` with a configurable lifetime.
- Profiles and Dashboard now show TCP latency and proxy latency as separate columns, with `Timeout` or `Unavailable` for a server that did not answer and an age marker for a cached value. A TCP result is never presented as a proxy result.
- Auto Server Select ranks candidates by measured proxy latency and reuses a cached measurement when it is still inside its lifetime; only when no proxy latency exists at all does it fall back to TCP, and the log and the connection line then say so explicitly.
- System tray: a native Windows notification-area icon built from the brand ICO, with the VPN state as a color badge, a tooltip carrying the active server and the connection state, and a menu offering Show VRT Connect, Connect/Disconnect, the active server and Exit. Minimizing the terminal window hides it into the tray (Minimize to Tray), the client's own quit action can do the same (Close to Tray), a double click restores the existing window, and the icon is re-added after Explorer restarts. The tray lives in the same process as the session: no second instance, no second core, no polling loop and no repaints while hidden. Settings: System tray, Minimize to Tray, Close to Tray; `H` hides the window. Starting a second copy now brings the running window forward instead of only failing.

### Changed

- Auto Server Select: subscription nodes named "Авто/Auto/Самый быстрый" resolve at connect time to the fastest reachable server of their subscription (country-scoped when the node name says a country, the node itself kept as the fallback). The ranking now uses proxy latency through the isolated check proxy, with TCP only as a labelled fallback.

## [0.1.0-alpha.8] - 2026-12-07

### Added

- Bypass Local Network toggle in Settings with the detected networks listed on the same page: connected Ethernet and Wi-Fi subnets (real Windows prefixes for IPv4 and IPv6, no fixed ranges) go DIRECT while all other traffic, including unrelated private ranges, keeps using the VPN. With the toggle off, the previous `ip_is_private` behavior is preserved.
- Per-interface DIRECT binding: subnets of each physical adapter leave through that adapter, so machines with simultaneous Ethernet and Wi-Fi reach both LANs; tunnel and virtual adapters are excluded by the Windows `HardwareInterface` flag.
- Local DNS handling: `.local`, `.lan` and `home.arpa` resolve through the detected LAN resolver over the owning interface, and session-scoped WFP permits (exact resolver addresses, port 53, TCP/UDP only) allow direct router DNS without weakening the leak guard or permitting arbitrary DNS. Permits are soft filters and cannot bypass third-party WFP policy.
- Tunnel sessions bake the detected scope at connect, end the session when a subnet or LAN resolver disappears, and fail explicitly against an installed service that predates the feature.

## [0.1.0-alpha.7] - Unreleased

- Render 249 country and territory images in Profiles and Dashboard through Sixel, with automatic ISO-code fallback. Keep one row per server and preserve provider grouping, search and sorting.
- Erase stale images, update text and paint new images in one synchronized frame. Cache prepared images per terminal cell size.
- Show the version in the footer, including in compact layouts and while a notification is visible.
- Open the installed shortcuts in a separate ConHost window with the VRT title and icon. Windows Terminal is available through the optional launcher.
- Extend the offline preview to cover Dashboard and Profiles with the same 629 test profiles.
- Add the Bypass Russian Domains split preset, independent GeoIP and GeoSite options, and domain suffix exceptions for both cores. Route application DNS through the VPN while the preset is active.

## [0.1.0-alpha.6] - 2026-11-29

### Added

- Local Rust/Ratatui pixel flags for ISO 3166-1 alpha-2 countries: six-cell, two-line presentation from local 5×4 patterns, real country colours and a neutral marker for unknown countries. Three colour rows plus a half-row background gap keep flags at roughly 2:1 and separate adjacent rows. No images, emoji fonts, network or graphics libraries.
- Country resolution from `country_hint`, flag emoji and server names; flag emoji is removed from displayed names.
- Collapsible subscription/provider groups keyed by the stable subscription id, with user titles, server counts, expanded markers and an active-server marker that remains visible when collapsed.
- Space and mouse toggling, persistent collapsed state in settings, and `N` subscription rename with a separate custom title that survives updates.
- Country, name, protocol and latency sorting inside each provider group without mixing providers.
- HALF is the default flag style. All five styles (ISO, HALF, CHIPS, FRAC, MICRO) are persisted in settings and can be cycled with `G` on Profiles or changed in Settings → Country flags.
- A 500-profile performance regression covers grouping and rendering; debug/test timings were about 3 ms per grouping pass and 34 ms per 160×40 draw.

### Fixed

- Profile selection remains compatible with grouped headers: Enter on a group selects its first server and moves the cursor into the group; Space and mouse only change visual expansion.
- Rows use two terminal lines for flags, with variable-height mouse hit regions; resize and empty-filter states remain safe.
- Provider membership is derived from `subscription_id`, so subscription refresh keeps servers in their group and collapsed state is not lost.

### Changed

- Version bumped to `0.1.0-alpha.6`; the build is prepared in a separate target directory and is not installed or published until approval.

## [0.1.0-alpha.5] - 2026-11-29

### Fixed

- Replaced the TUI wordmark with the exact supplied Unicode block logo. The company line and slogan now sit directly below it, the logo uses the active theme's accent color, and no gradient is applied inside the TUI.
- The TUI header is 9 rows when the wordmark fits and falls back to the compact `VRT Connect` label when the window is narrower or shorter.
- Terminal-preview rendering tests now assert the exact logo and subtitles in all seven built-in themes, compact fallback sizes and resize transitions.
- The installer shortcut archiver now moves only shortcuts that target a portable VRT copy; the single installed `VRT Connect.lnk` is preserved.

### Changed

- Version bumped to `0.1.0-alpha.5`; the release is prepared locally and is not published on GitHub until visual review. External PNG/ICO assets, the EXE icon and installer artwork are unchanged.
- Live verification: alpha.5 setup exited 0, client and service report `0.1.0-alpha.5`, service Running, the 7-file user-data manifest is byte-identical before/after, the single `VRT Connect` shortcut launches and closes, and `tun-preflight` succeeds.

## [0.1.0-alpha.4] - 2026-11-29

### Fixed

- The Inno child now imports `Microsoft.PowerShell.Security` explicitly before applying the service-directory ACL, with an `icacls`/SID fallback for restricted Windows PowerShell hosts. This fixes the alpha.3 setup failure at `Set-Acl` before any service binary or application file was changed.
- The failed alpha.3 attempt left the installed alpha.2 client and the old service binary in place; the pre-alpha3 snapshot is available under `Program Files\VRT Connect Upgrade Backup-before-alpha3`.

### Changed

- Version bumped to `0.1.0-alpha.4`; the installer and portable ZIP are rebuilt from the corrected payload. Alpha.3 is superseded.
- Verified on the live workstation after stopping the tunnel: alpha.4 setup exited 0, installed client and service report `0.1.0-alpha.4`, service is Running, no VRT adapter is active, and the shortcut launches and closes cleanly.

## [0.1.0-alpha.3] - 2026-11-29

### Added

- New QUEEN-inspired pixel wordmark and `VRT` icon: a hand-built 7×9 block font, cyan-to-pink gradient, layered offset outlines, multi-resolution ICO, refreshed Inno wizard artwork and a matching ASCII mark.
- The interactive client restores and activates its console window on startup, so a launch is visible even when the shortcut opens behind another window.

### Fixed

- TUI shutdown is bounded: a pending start gets a two-second grace, a stop gets at most eight seconds, background file/process tasks are aborted, and the client exits explicitly after terminal restoration. Closing the window no longer leaves `vrt.exe` holding the singleton and blocking a second launch.
- Includes the installer repairs that followed alpha.2: the pre-install state check no longer runs WMI inside Inno, only `Up` `vrt-*` adapters count as an active tunnel, service queries use SCM/`sc.exe`, SHA-256 uses .NET, and 32-bit PowerShell resolves the 64-bit Program Files path.
- Shortcuts use the installed client through `conhost`; a verified installation archives a personal portable or duplicate shortcut instead of deleting it. The actual data root is `%LOCALAPPDATA%\VRT\VRTConnect\data`, with the legacy tree used only when the new root is empty.

### Changed

- Version bumped to `0.1.0-alpha.3`; the installer and portable ZIP are rebuilt from the same verified payload.
- Old portable/build artifacts on this workstation were removed; current user data, the service and rollback snapshots were preserved.

## [0.1.0-alpha.2] - 2026-11-29

### Added

- Native Inno Setup installer for Windows x64: installation under `Program Files\VRT Connect`, English and Russian wizard, optional common desktop shortcut, Start menu and Apps & Features entry, optional launch after installation, service registration/update, upgrade and uninstall.
- Embedded VRT icon and Windows VERSIONINFO resource in `vrt.exe`.
- Single-instance TUI mutex, also checked by the installer through `AppMutex`.
- Service wrappers for setup and uninstall that reuse the protected `Install-VrtTunService.ps1` mechanism and detect active tunnels.
- Branded dark installer wizard using the VRT logo and the black/teal palette.
- Reproducible `Build-Installer.ps1` and `Build-Portable.ps1` scripts, producing the setup executable and the portable ZIP with SHA-256 manifests.

### Fixed

- Service setup computes SHA-256 through .NET, including when Windows PowerShell cannot resolve `Get-FileHash`. Setup requires successful service registration and verifies that the installed client and core match the service payload. Errors and recovery snapshots persist under `Program Files\VRT Connect Installer Logs`.
- Setup no longer queries WMI inside the Inno process. A separate Windows PowerShell 5.1 check reports client, active-tunnel, service-transition and query-error states with a persistent log, so the generic `SWbemObjectSet` failure cannot abort `PrepareToInstall`.
- The idle check counts only `vrt-*` adapters whose operational status is `Up`. More than one hundred stale `Down`/`NotPresent` Wintun adapters no longer block a legitimate update or uninstall.
- Setup creates one common launcher per location and removes older doubled-extension shortcuts only after checking their targets. Existing portable binaries and per-user data stay in place. An existing legacy `%LOCALAPPDATA%\VRTConnect` data directory remains usable when the new `%LOCALAPPDATA%\VRT\VRTConnect\data` root has no data.
- Installer and Start menu shortcuts launch the client through `conhost.exe`, restoring a separate classic VRT window, and `vrt.exe` sets the branded console title. A personal portable or duplicate `VRT Connect.lnk` is archived under `%LOCALAPPDATA%\Programs\VRTConnect-backup` after a verified installation instead of being deleted.
- Service and uninstall helpers query SCM through `sc.exe` and `ServiceController` instead of CIM, retry the interactive-user SID lookup, and reject active clients, active adapters and a route journal before changing service binaries.
- Closing or quitting the TUI now has a bounded shutdown: a pending start gets a two-second grace, a stop gets at most eight seconds, background file/process tasks are aborted, and the client calls `process::exit` after terminal restoration. A closed `vrt.exe` no longer lingers in the background holding the singleton and blocking the next launch.
- Keep the Ratatui buffers and the Windows terminal viewport in sync through resize bursts, including when the window returns to the previous dimensions. Reset stale mouse coordinates and repaint the viewport only when its contents have been invalidated.
- Preserve complete graphemes in clipped text fields and prevent wide characters behind a dialog from overwriting its border. The interface still uses Unicode borders and Braille charts.
- The desktop shortcut is created on the common desktop, so an over-the-shoulder UAC elevation no longer places it on the elevating administrator's desktop.
- Service upgrades now replace `sing-box.exe` together with `vrt.exe`, with SHA-256 validation, backup and rollback.
- New service registrations grant the interactive console user's SID instead of the elevating administrator's SID.
- A second interactive TUI instance exits with a clear error instead of competing for local ports and the tunnel session.

### Changed

- Skip idle redraws when the interface state and viewport have not changed.
- Version bumped to `0.1.0-alpha.2`; the installer and portable ZIP are rebuilt from the same verified payload.

### Security

- Setup refuses to install or update while VRT Connect is running or an active (Up) VRT adapter or route journal exists. It never stops the client or service automatically and never starts the VPN.
- Uninstall removes only the VRT service, installed files and shortcuts, and preserves subscriptions, profiles, settings, HWID and themes in `%LOCALAPPDATA%\VRT\VRTConnect\data` (or the legacy `%LOCALAPPDATA%\VRTConnect` tree when it is the active root).

## [0.1.0-alpha.1] - 2026-11-29

First public alpha release of VRT Connect by Vector Runtime Technologies.

### Added

- Native Rust workspace with shared configuration, themes, protocol models, subscription import, core orchestration, Windows networking and Ratatui frontend.
- Seven-screen terminal interface: Dashboard, Profiles, Subscriptions, Split tunneling, Connections, Logs and Settings, with keyboard and mouse navigation, `F1` help, English and Russian localization.
- sing-box and Xray-core discovery, configuration generation, validation over stdin, process lifecycle and metrics integration.
- System-wide TUN through Wintun and the `VRTConnectTunnel` Windows service, with typed named-pipe IPC, transactional route/DNS changes and rollback on disconnect or crash.
- Per-application split tunneling with `DIRECT`, `TUNNEL` and `BLOCK` actions, include/exclude modes and full executable path matching.
- Subscription import for URI links, base64 lists, Xray JSON, sing-box JSON, Clash/Mihomo YAML and plain lists, including `subscription-userinfo` metadata, deduplication and last-good caching.
- Real-time traffic counters, active connections, memory, uptime and TCP latency probes where the selected core exposes them.
- Seven built-in themes and user themes loaded from JSON.
- CLI commands: `import`, `subscribe`, `refresh`, `profiles`, `run`, `check-split`, `routes`, `apps`, `app-tree` and `tun-preflight`, with redacted `--json` output.
- Windows x64 release archive containing the application, verified sing-box 1.14.5 and Xray-core 26.11.9 binaries, geo data, service installer, licenses and SHA-256 checksums.
- Documentation: English and Russian README, security policy, third-party notices, dependency inventory and verification reports.

### Security

- Unprivileged client with a minimal privileged service and a fixed, typed request API.
- Core configurations containing credentials are passed over stdin; managed launches do not write temporary profile files.
- Profiles that disable TLS certificate verification are rejected.
- Secrets are redacted at serialization boundaries and excluded from default JSON output.
- The service directory is restricted to Administrators and SYSTEM, and the installer validates SHA-256 for both executables.
- Full TUN installs a temporary WFP DNS guard outside Wintun and verifies both halves of each enabled address family before activating DNS.
- General kill switch requests return an explicit "not implemented" error rather than a simulated state.

### Known limitations

- Parent-process routing is not implemented; `include_children` rules are rejected. Shared `java.exe`/`javaw.exe` runtimes cannot be isolated safely.
- The general kill switch is not implemented.
- Windows system proxy configuration is manual; only local SOCKS/HTTP mode is provided.
- Full TUN and split tunneling require sing-box. Xray runs in local proxy mode only.
- Service installation is script-based; no MSI installer is included.
- Full TUN cannot start when another VPN owns or intercepts the default route.
- Xray exposes fewer metrics than sing-box; unavailable values render as `N/A`.
- Windows 11 x64 only; no Linux backend yet.
- Binaries are not Authenticode-signed and the project has not undergone an independent security audit.
