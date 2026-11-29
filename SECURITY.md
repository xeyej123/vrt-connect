# Security policy

## Supported versions

VRT Connect is in public alpha. Security fixes are applied to the latest `0.1.x` alpha release only. Older alpha builds are not maintained.

| Version | Supported |
| --- | --- |
| 0.1.0-alpha.6 | Yes |
| 0.1.0-alpha.5 | No |
| 0.1.0-alpha.4 | No |
| 0.1.0-alpha.3 | No |
| 0.1.0-alpha.2 | No |
| Earlier development builds | No |

## Reporting a vulnerability

Do **not** open a public issue for a suspected vulnerability.

Use GitHub's private vulnerability reporting on the repository's **Security** tab ("Report a vulnerability"). This creates a private advisory visible only to the maintainers.

Please include:

- the VRT Connect version (`vrt --version`) and Windows build;
- the affected component (TUI, CLI, service, subscription parser, route rollback, and so on);
- reproduction steps or a minimal proof of concept;
- the observed and expected behavior;
- any relevant logs with credentials, UUIDs, subscription URLs and device identifiers removed.

Never send real subscription URLs, access tokens, private keys, UUIDs or personal network captures. Replace them with synthetic values.

We aim to acknowledge reports within five business days and to agree on a disclosure timeline with the reporter. This is a best-effort alpha project, not a commercial support contract.

## Scope

In scope:

- the unprivileged client, TUI and CLI;
- the `VRTConnectTunnel` service, its named pipe and request validation;
- Windows route, DNS and WFP handling, including rollback after crashes;
- subscription and profile parsers handling untrusted input;
- secret handling, redaction and JSON/log output;
- privilege boundaries between the client and the service.

Out of scope:

- vulnerabilities in sing-box, Xray-core, Wintun or Windows itself — report those upstream;
- VPN provider infrastructure, subscription panels and their HWID policies;
- denial of service against your own machine that requires administrator rights;
- issues that require an already compromised host or a modified core binary.

## Security design

- The TUI, CLI and business logic run unprivileged. Privileged network operations are confined to a Windows service.
- The service exposes a fixed, typed, size-limited request API over a local named pipe. It rejects remote clients and never executes arbitrary commands or paths supplied by the client.
- The service installation directory is owned by Administrators/SYSTEM with an ACL that denies ordinary users write access. The installer rejects reparse points and validates SHA-256 hashes before installation or update.
- Core configurations containing secrets are written to core stdin after the process is placed in a Job Object. Managed launches avoid temporary credential files.
- Profiles with disabled TLS verification are rejected.
- Network changes are journaled, bound to the adapter created by VRT and removed on disconnect, service exit or watchdog rollback. Other VPN clients' adapters and routes are left untouched.
- The Inno Setup installer runs elevated and reuses the protected service installer, including SHA-256 validation. It refuses to install, update or uninstall while the client or an active (Up) VRT adapter or route journal is present, never stops the client or service automatically, and never deletes `%LOCALAPPDATA%\VRT\VRTConnect\data` or the legacy `%LOCALAPPDATA%\VRTConnect` tree.
- The general kill switch is not implemented. VRT returns an explicit error instead of displaying a false protected state.

## Alpha statement

The project has not received an independent security audit. The attack surface includes a privileged local service, Windows Filtering Platform filters and parsers for untrusted subscription content. Treat the alpha as experimental software and test it in a controlled environment.
