# VRT Connect — Linux split tunneling

Per-application routing is available in **TUN mode**. VRT compiles each enabled
rule into a sing-box `route.rules` entry with `process_path_regex`, so the
decision is made from the executable the kernel reports for the socket owner,
not from a path typed into a configuration file.

## Rule model

Each application rule has a path, an action and an enabled flag:

| Action | Effect |
| --- | --- |
| `DIRECT` | Matching traffic leaves the VPN and uses the normal uplink. |
| `TUNNEL` | Matching traffic goes through the selected profile. |
| `BLOCK` | Matching traffic is rejected. |

`SplitMode::Exclude` (shown as **Tunnel by default**) sends unmatched traffic
through the tunnel. `SplitMode::Include` (**Direct by default**) sends unmatched
traffic directly. Toggle the mode with `M` on the Split screen.

Rules are evaluated in list order; the first matching executable wins. Paths
are absolute, case-sensitive POSIX paths. VRT resolves symlinks and folds
`/snap/<name>/<revision>/...` to `/snap/<name>/current/...`; the compiler turns
that into `/snap/<name>/[0-9]+/...`, so a Snap refresh does not invalidate the
rule. The kernel's ` (deleted)` marker is stripped so a package upgrade of the
binary keeps matching.

`include_children` (ancestry matching) is **not implemented**: sing-box exposes
no parent-process predicate. The Linux UI does not display the column, and a
rule with the flag is rejected instead of silently matching too much.

## Choosing an application

On the Split screen:

| Key | Picker |
| --- | --- |
| `A` | Installed applications (APT/XDG, Flatpak, Snap) |
| `F` | Filesystem browser; only directories and executable files are listed |
| `I` | Manual absolute path |
| `P` | Live processes from `/proc` |

### `A` — installed applications

The catalog reads desktop entries from `XDG_DATA_DIRS`, the user data
directory, the Flatpak exports and `/var/lib/snapd/desktop/applications`. A
desktop `Exec=` line is a launcher description, not necessarily the executable
the kernel reports, so VRT follows the chain:

- `/usr/bin/env` and leading options/variables;
- a resolved symlink to its target (the file picker uses the same resolver);
- simple `#!/bin/sh`/`bash` wrappers whose `exec` target is one application
  binary;
- Flatpak deployment metadata (`command=`) to `/app/bin/<command>`;
- Snap `meta/snap.yaml`, `$SNAP` expansion and launcher scripts to
  `/snap/<name>/current/...`.

A row is **Ready** only when the chain ends in one application-specific
executable. Wrappers that start a shared interpreter (`python3 main.py`,
`java -jar ...`, `sh -c ...`), use command substitution or otherwise cannot be
reduced to one binary are shown as **Start app → P**. Two Flatpak applications
that expose the same sandbox path are marked **Ambiguous** because a single
rule cannot select one of them.

### `F` — files

The file browser starts in `$HOME` and lists directories plus files with an
execute bit. Selecting a symlink resolves it to the kernel-visible executable;
a file inside a Flatpak deployment maps to `/app/...`; a symlink to
`/snap/bin/<app>` resolves to the Snap application, not to snapd.

### `I` — manual path

The value must be an absolute path to one executable. Relative paths, `..`,
control characters and Windows paths are rejected. A launcher script is
accepted only when it reduces to exactly one application binary. The dialog
shows the resolved path before saving.

### `P` — running processes

`/proc` is scanned without blocking the UI. Races, permission errors, kernel
threads and zombies are skipped per entry. A process whose executable is hidden
from the current user has no path and cannot be selected. For Flatpak and Snap
processes, the cgroup identifies the application:

```
app-flatpak-org.vinegarhq.Sober-2374727182.scope
snap.firefox.firefox-941a9039-c040-4d67-afb7-2c8ffbd56371.scope
```

## Verified behaviour

Unit tests cover desktop parsing, symlinks, wrappers, shared interpreters,
Flatpak metadata, Snap manifests, cgroup parsing, ambiguity and Flatpak host
path mapping. The privileged suite `scripts/linux/test-split.sh` runs real
DIRECT/TUNNEL/BLOCK sockets in a private network namespace, including IPv6
destinations, two instances, a restart and two separate JREs.

A rootless runtime test additionally drove sing-box's mixed inbound with real
sockets and the same `process_path_regex` compilation used by the app:

| Client path | TCP | UDP |
| --- | --- | --- |
| rule → `TUNNEL` | reached the SOCKS proxy | reached the SOCKS UDP relay |
| rule → `BLOCK` | rejected | no response |
| no rule, Include default | direct | direct |

That proves the routing engine matches the owning process for both TCP and
UDP. The TUN datapath itself (interface, routes, nftables guard, DNS hijack)
is covered by `scripts/linux/test-tun.sh` and the test report.

## Real applications

| Application | Source | Resolved executable |
| --- | --- | --- |
| Firefox | Snap | `/snap/firefox/current/usr/lib/firefox/firefox` |
| Sober | Flatpak | `/app/bin/sober` |
| Files (Nautilus) | APT | `/usr/bin/nautilus` |

A running Snap/Flatpak process is matched through its cgroup; the catalog also
works while the application is stopped because it resolves the declared
launcher and deployment metadata. An opaque launcher is the exception: start
the application and pick its live process.

## Known limitations

- No ancestry/child-process matching.
- Xray is not used for Linux TUN; Xray TUN is rejected explicitly.
- A rule targets one executable. Applications that share an interpreter (for
  example every program using `/usr/bin/python3`) cannot be separated by
  executable path alone; use a launcher that runs an application-specific
  binary or the live process picker.
- Snap rules follow the stable `current` path, not a revision. A revert to an
  older revision keeps working; two installed revisions of the same app run the
  same rule.
- Flatpak rules use the sandbox path. A custom Flatpak installation prefix that
  is not discoverable through the standard roots is not listed automatically;
  the live process picker still shows the `/app/...` path.
- A rule on a shared runtime binary such as `/usr/bin/bwrap` is possible when
  selected explicitly, but it is broad. The catalog never offers such a rule
  for an application.
