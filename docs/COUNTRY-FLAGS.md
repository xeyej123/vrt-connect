# Country flag images

The app embeds raster artwork for the 249 officially assigned ISO 3166-1 alpha-2 codes. It uses transparent Sixel images in the Profiles list and Dashboard. Each server keeps one text row and a five-cell flag column. Images fit inside four cells with a text gap. Sixel uses the actual host cell dimensions and individual image colors. Small emblems are still constrained by the row's height in pixels.

## Open the offline gallery

In PowerShell from the repository, open the preview in a new Windows Terminal window. It uses 629 synthetic profiles and a temporary data directory.

```powershell
$preview = (Resolve-Path 'target\alpha7\release\examples\terminal-preview.exe').Path
wt.exe -w new new-tab --title 'VRT Connect | Offline preview' --suppressApplicationTitle $preview --full-preview
```

Start on Dashboard, press `2` for Profiles and `1` to return. `/` searches, `s` sorts and Enter on a server previews the selection on Dashboard. `g` switches IMAGE and ISO, `t` cycles the seven themes, `l` changes language, and `q` exits. Use the arrows, Page Up / Page Down, Home and End to compare how images move with profiles. The first rows show common flags and all eleven examples requested for the gallery. To try the legacy host, run `& "$env:SystemRoot\System32\conhost.exe" $preview --full-preview`.

Windows Terminal gained Sixel support in the 1.22 series. Availability in the built-in Windows Console Host depends on the Windows build. On Windows the application queries the active host for both Sixel and text-cell pixel dimensions; when either is missing it renders ISO text. On Linux and other POSIX terminals (`crates/vrt-tui/src/sixel.rs`) the client sends the same DA1 capability query and the `CSI 16 t` cell-size query directly to the tty, reads the replies from the raw input descriptor and requires Sixel capability plus a bounded cell size from the `CSI 16 t` reply (or the tty pixel size ioctl). `VRT_SIXEL=0` disables the probe; `VRT_SIXEL=1` forces image rendering on a host that supports Sixel but omits the capability. Window resizing and scrolling are supported. Windows Terminal reports a virtual Sixel grid, which scales with the font. The Settings label displays `IMAGE / ISO` when images are requested and the host responds without the required capabilities. [Microsoft's Sixel implementation announcement](https://github.com/microsoft/terminal/discussions/17809) · [Microsoft's supported geometry queries](https://github.com/microsoft/terminal/discussions/18593)

## Data and rendering

The terminal renders the artwork only for visible rows. Old images are erased before Ratatui updates text and new images are written after it finishes the frame. A cached image is reused for the same country and cell size. A dialog hides the image layer until it closes. Clearing, text and image output share a synchronized update on supporting hosts. The renderer and atlas are platform-independent; only the capability probe and image-cell geometry are host-specific.

Country selection uses a recognized provider hint, a valid flag in the original label, an explicit uppercase code, the longest matching name, then known city names. Conflicting names at the same precedence remain unresolved. This is descriptive metadata. The endpoint and routing are independent of the displayed country.

`scripts/Generate-CountryFlags.py` writes `assets/country-flags.bin` and `crates/vrt-protocols/src/countries.tsv`. The pinned sources are flag-icons 7.5.0 SVGs, Unicode CLDR 48 names and pycountry 24.6.1 ISO identifiers. Generation uses Pillow and resvg-py 0.2.6. The app fetches no artwork at runtime. [Flag artwork](https://github.com/lipis/flag-icons/tree/v7.5.0) · [CLDR territory data](https://github.com/unicode-org/cldr-json/tree/48.0.0)

## Separate application window

Installed shortcuts open the system Console Host with the VRT title and icon. The optional `vrt-window.exe` launcher opens Windows Terminal in a separate window when available and otherwise uses ConHost. `vrt-window.exe --conhost` selects ConHost explicitly. No host settings or profile files are edited. Windows Terminal manages its own tab and taskbar icons.

## Linux verification (2026-12-14)

On the Ubuntu 26.10 GNOME/Wayland host, Kitty answered the probe without the
Sixel attribute, so the tested session rendered the ISO fallback (`AU`, `BR`,
`CA`, `DE`, `FI`, `FR`, `JP`, `PL`) with no escape output. A pseudo-terminal
that answered DA1 with attribute 4 and `CSI 16 t` with a 9x19 cell made the
client emit nine Sixel streams; the eight unique 22x17 rasters were decoded and
visually checked. No physical Sixel display was available for this audit, so
the composition on real sixel hardware remains unverified; `VRT_SIXEL=1`
forces the probe for terminals that support Sixel but omit the DA1 attribute.
