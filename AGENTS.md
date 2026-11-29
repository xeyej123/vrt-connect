# AGENTS.md — VRT Connect

Universal VPN/proxy client for Windows 11. Rust workspace. TUI (Ratatui) + CLI over shared business logic. Network cores: sing-box, Xray-core (external binaries, never bundled in git).

## Build & test

```
cargo build                 # debug
cargo build --release       # release EXE: target/release/vrt.exe
cargo fmt --all             # format (required before commit)
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace      # unit + integration tests
.\scripts\Build-Installer.ps1  # Inno Setup 6.7+, output dist\installer\VRT-Connect-Setup-x64.exe
.\scripts\Build-Portable.ps1   # portable ZIP from the same verified payload
```

The installer source is `installer/VRT-Connect.iss`; `dist/` is generated and gitignored. The installer embeds the VRT icon in `vrt.exe` through `crates/vrt-cli/build.rs` and `vrt.rc`. Never run the setup or stop the VRT service during routine builds.

Builds use the MSVC toolchain from Visual Studio Build Tools 2022 (MSVC 14.44 or newer) with the Windows 11 SDK. If `link.exe` is not found, initialize the developer shell via `VsDevCmd.bat`/`vcvars64.bat` in the same command as cargo.

Network cores are stored under `cores/<name>/<version>/` (gitignored). Official sources only: github.com/SagerNet/sing-box, github.com/XTLS/Xray-core. Verify SHA-256 against release `.dgst` when provided.

## Architecture

- `vrt-config` — typed settings, atomic save (tmp+rename), schema version + migrations, storage layout under `%LOCALAPPDATA%\VRT\VRTConnect\data` (legacy `%LOCALAPPDATA%\VRTConnect` is reused only when the new root is absent).
- `vrt-themes` — palette model, 7 built-in themes, user themes from TOML/JSON files. Provider metadata must NEVER change the active theme.
- `vrt-protocols` — platform-independent server/profile models (VLESS, VMess, Trojan, Shadowsocks, Hysteria2, TUIC, SOCKS, HTTP, WireGuard) + transport/security params. No core-specific JSON here.
- `vrt-subscriptions` — import engine: URI links, base64 (std + url-safe), Xray JSON, sing-box JSON, Clash/Mihomo YAML, plain lists; subscription-userinfo headers; caching; dedup. All subscription content is UNTRUSTED input.
- `vrt-core` — orchestration: backend abstraction, config generation dispatch, process lifecycle, metrics (Clash API / Xray stats API), split-tunnel rule compilation.
- `vrt-network-windows` — Windows-specific: adapters, routes, process enumeration, WFP kill switch, transactional network state with rollback. Keep ALL winapi code here; other crates stay platform-independent so a Linux backend can be added later.
- `vrt-tui` — Ratatui frontend. No business logic beyond view state.
- `vrt-cli` — `vrt` binary: TUI by default, subcommands share vrt-core. `--json` output must not contain secrets.

Privilege boundary: TUI and business logic run unprivileged. Privileged operations (TUN, routes, firewall, service) go through a minimal Windows service with named-pipe IPC and a fixed validated request API — never arbitrary command execution.

## Hard rules

1. NO fake functionality. No synthetic traffic numbers, no fake logs, no placeholder "connected" states. Unavailable data renders as N/A. Demo mode, if present, is explicitly labeled and separated from real backends.
2. NO TODO stubs for critical features in shipped paths. If something is not implemented, surface an explicit error/status, document it in docs/ROADMAP.md.
3. Secrets (UUIDs, passwords, subscription tokens, private keys) never appear in logs or default JSON output. Redact at serialization boundaries.
4. Never weaken system security: no disabling Defender/Firewall/Secure Boot, no unsigned drivers, no TLS verification bypass by default.
5. Network changes are transactional: snapshot prior state, apply, and on disconnect/crash remove ONLY our own changes. Never touch other VPN clients' adapters/routes (for example AmneziaVPN or Quattro VPN).
6. Split tunneling must be verified by actual route diagnostics, not by "rule exists in config". Do not globally exclude java.exe/javaw.exe for Minecraft; match full process path + parent chain.
7. UI strings live in i18n tables (RU/EN), not inline in business logic.
8. Design: brand palette in vrt-themes, ASCII logo in assets/ascii. No emoji, no decorative gradients, no nested cards, every visual element must have a function. See docs/DESIGN-SYSTEM.md.
9. Don't invent library APIs — check docs/source of the actual dependency version. sing-box config schema: https://sing-box.sagernet.org/configuration/ ; verify fields against the installed core version with `sing-box check`.
10. Git: logical commits per stage, no destructive commands, don't overwrite uncommitted work. cargo fmt + clippy + test must pass before commit.

## Storage layout (%LOCALAPPDATA%\VRT\VRTConnect\data)

The legacy `%LOCALAPPDATA%\VRTConnect` tree is used only when the new root has no data; it is never copied or migrated silently.

- `config.json` — user settings (schema-versioned)
- `subscriptions/` — cached subscription bodies + parsed profiles
- `secrets/` — ACL-restricted secret material
- `themes/` — user themes
- `logs/` — rotating logs (redacted)
- `state/` — runtime/service state, network snapshots for rollback

## Testing

Fixtures for every supported import format live in `tests/fixtures/`. Malformed-input tests are mandatory for parsers. Network experiments that change system state require rollback capability and must be opt-in (`#[ignore]` tests run explicitly), never part of default `cargo test`. Installer, service, UAC and uninstall checks are manual and documented in `docs/INSTALL-TEST.md`; run them in a maintenance window or a VM, not during a live VPN session.