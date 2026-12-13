# VRT Connect — Linux development

## Layout

```
crates/vrt-tui           Ratatui interface (shared)
crates/vrt-cli           `vrt` binary, subcommands, Linux daemon entry points
crates/vrt-core          backend, config generation, split rules, metrics
crates/vrt-core/src/linux.rs         resolver, `vrt doctor`, public IP
crates/vrt-core/src/linux/tunnel.rs  systemd daemon and socket client
crates/vrt-core/src/linux/process.rs /proc process discovery
crates/vrt-core/src/linux/apps.rs    installed apps and launcher resolution
crates/vrt-tui/src/sixel.rs          POSIX Sixel capability probe
crates/vrt-config        settings and XDG storage
packaging/linux          unit, sysusers, maintainer scripts, desktop, icon
scripts/linux            TUN namespace tests and package builders
```

## Build and test

```sh
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets
cargo test --workspace
```

Cores are discovered from `./cores/<name>/<version>/<binary>` and from
`/usr/lib/vrt-connect/cores`. Tests that need a core skip when it is absent, so
`cargo test` works on a bare checkout; download the pinned cores to run them for
real:

- sing-box 1.14.6 — `sing-box-1.14.6-linux-amd64.tar.gz`
- Xray 26.11.9 — `Xray-linux-64.zip` (keep `geoip.dat` and `geosite.dat`)

## Packaging

```sh
cargo build --release -p vrt-cli --bin vrt
scripts/linux/package-debian.sh   --skip-build --out dist
scripts/linux/package-rpm.sh      --skip-build --out dist
scripts/linux/package-arch.sh     --skip-build --out dist
scripts/linux/package-portable.sh --skip-build --out dist
scripts/linux/package-appimage.sh --skip-build --out dist \
    --appimagetool /path/to/AppRun --runtime /path/to/runtime-x86_64
```

The Debian builder assembles the tree and calls `dpkg-deb --root-owner-group`,
so no root and no debhelper are required. Maintainer scripts live in
`packaging/linux/debian/`; shared install logic is
`packaging/linux/service-setup`. The RPM builder needs `rpmbuild` (or set
`RPMBUILD`); the Arch builder uses `bsdtar` for `.MTREE` when available. The
AppImage builder needs an extracted `appimagetool` and a type-2 runtime; both
are published by the AppImage project. No builder writes outside `dist/` and
temporary directories.

## Privileged testing

The TUN path needs `CAP_NET_ADMIN` and nftables. `scripts/linux/test-tun.sh`
keeps everything inside a private network namespace:

```sh
scripts/linux/test-tun.sh ./target/release/vrt ./cores/sing-box/1.14.6/sing-box
```

It requires a kernel that allows unprivileged user namespaces. On Ubuntu 24.04+
AppArmor restricts them; the CI job relaxes
`kernel.apparmor_restrict_unprivileged_userns` on the ephemeral runner. On a
development machine use a VM, never the host with a live VPN.

### Recommended VM loop

Any Ubuntu 24.04 VM with root works. A rootless QEMU/KVM setup is enough:
boot an official cloud image with a cloud-init seed, install the built `.deb`,
then run both suites against the packaged paths:

```sh
sudo scripts/linux/test-tun.sh   /usr/bin/vrt /usr/lib/vrt-connect/cores/sing-box/1.14.6/sing-box
sudo scripts/linux/test-split.sh /usr/bin/vrt /usr/lib/vrt-connect/cores/sing-box/1.14.6/sing-box
```

The split test needs `tcpdump` for the DNS-egress assertion and two JREs plus
`javac` for the Java case (`openjdk-21-jdk-headless`, `openjdk-17-jre-headless`);
it skips those assertions with a message when they are missing. Because
`tcpdump` drops privileges it captures nothing inside a user namespace unless
started with `-Z root`.

For the installed service (not a namespace), test DNS from a detached script:
bring the tunnel up, send queries, and capture the uplink with
`tcpdump -i <iface> -Z root port 53`. The tunnel blocks the SSH session itself,
so the script must always disconnect and write its log to a file.

For manual VM testing, capture the baseline first:

```sh
ip -4 addr; ip -6 addr; ip route show table all; ip rule show
nft list ruleset; cat /etc/resolv.conf
```

then connect, test, disconnect, and diff against the baseline.

## Platform code conventions

- Anything Windows-specific stays behind `#[cfg(windows)]`; anything Linux-only
  behind `#[cfg(target_os = "linux")]`. “Not this platform” branches use
  `#[cfg(not(any(windows, target_os = "linux")))]` so the code stays honest on
  other Unixes.
- Shared crates must keep compiling for Windows. Before pushing, run:

  ```sh
  cargo check --workspace --all-targets --target x86_64-pc-windows-gnu
  ```

  (requires `rustup target add x86_64-pc-windows-gnu` and a mingw GCC).
- Do not fork shared logic for Linux. The split compiler, config generator,
  storage model and TUI are common; only syscalls and service plumbing differ.
- New user-visible strings go through `crates/vrt-tui/src/i18n.rs` with both
  English and Russian text.

## Adding a Linux diagnostic

Add a `Check` in `crates/vrt-core/src/linux.rs::diagnostics`. Return a `detail`
with observed state and, for failures, a concrete safe `fix`. Never print
profile secrets, subscription URLs or tokens. `vrt doctor` exits non-zero when
any check fails, which makes it usable in CI.

## Release checklist (Linux)

1. `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`.
2. Windows cross-check.
3. Verify the core archives against the publishers' `.dgst`/SHA-256 and compare
   the extracted files with `cores/`.
4. Build the `.deb` and install it on a clean Ubuntu VM as a normal user.
5. Sign out/in, then `vrt doctor` — all PASS except optional IPv6.
6. Connect with a test profile; verify IPv4/IPv6, DNS, TCP/UDP, QUIC.
7. Add a Minecraft/JVM rule from the process picker; verify the process really
   uses the selected path.
8. Disconnect; diff network state against the baseline.
9. `SIGKILL` the daemon; confirm `ExecStopPost` restores the network.
10. Upgrade over the previous version; confirm settings, profiles and rules
    survive. Remove; confirm no system files remain and user data is intact.
11. Build every available format, run the binaries from the extracted payloads
    and write `SHA256SUMS`.
