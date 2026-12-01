# VRT design system

VRT Connect is a terminal product. The interface must stay legible, quiet and functional at small terminal sizes.

## Identity

- Company: **Vector Runtime Technologies**
- Product: **VRT Connect**
- Tagline: **BEYOND THE INTERFACE**
- ASCII logo: [`assets/ascii/vrt.txt`](../assets/ascii/vrt.txt). Do not replace it with an image logo in terminal surfaces.
- Application icon: [`assets/vrt.ico`](../assets/vrt.ico), a multi-size ICO (16, 24, 32, 48, 64, 128, 256 px). Source artwork: [`assets/vrt-logo.png`](../assets/vrt-logo.png).
- Installer: Inno Setup 6.7 with `WizardStyle=modern dark`, system fonts and no additional GUI framework. The branded wizard panel uses the black `#070809` background, the VRT logo and the teal `#52D8C5` accent only where Inno Setup permits custom imagery.
- Voice: direct, technical, no marketing superlatives, no emoji.

## Brand palette

The default theme is the brand reference. Other built-in themes may change accents but must preserve contrast and the same semantic roles.

| Role | Hex | Use |
| --- | --- | --- |
| Background | `#070809` | Terminal background |
| Surface | `#101416` | Selected rows, panels, dialogs |
| Accent | `#52D8C5` | Brand teal, focus, active navigation, primary actions |
| Text | `#E5E9EF` | Primary text |
| Muted | `#849197` | Secondary labels, hints, disabled values |
| Success | `#50D890` | Connected state, successful validation |
| Warning | `#E6C45A` | Degraded state, pending verification |
| Error | `#FF505A` | Failures, blocked state, destructive actions |

Built-in themes: `default`, `phosphor`, `morpheus`, `blackhole`, `violet`, `amber`, `monochrome`. User themes are JSON files in `%LOCALAPPDATA%\VRT\VRTConnect\data\themes\` (legacy `%LOCALAPPDATA%\VRTConnect\themes\` is used only when the new root has no data). A provider or metadata change must never silently change the active theme.

## Layout

- Seven screens, one navigation bar, one keyboard hint line. No nested cards.
- Every visual element must carry information or an action. Decorative gradients, glow, emoji and ornamental dividers are prohibited.
- Tables are the primary data structure. Selection uses the surface color; focus uses the accent color.
- Dialogs are single-level. Confirmation, text input, rule editing, file and process pickers are separate dialog kinds.
- At sizes below 38 columns by 12 rows, render a single instruction to enlarge the terminal instead of a broken layout.

## Data honesty

- Unavailable metrics render as `N/A` / `Н/Д`, never as zero or a synthetic trend.
- Connection state is derived from the core process and, for TUN, the service acknowledgement. There is no cosmetic "connected" state.
- Errors state what failed and what the user can check. Do not claim a rollback that was not confirmed.

## Typography and localization

- Monospace terminal text only.
- All user-facing strings live in `crates/vrt-tui/src/i18n.rs` with English and Russian variants.
- Labels are short. Keys are documented on screen and in `F1` help.
- Mouse support is additive; every action must also have a keyboard path.

## Motion

- The interface ticks at 150 ms for data refresh. Motion must not delay input.
- Animations are optional through settings and must not encode essential status.

## Accessibility

- Color is never the only signal: pair it with text such as `Connected`, `Blocked`, `N/A`.
- Respect reduced-color mode by mapping RGB values to the nearest xterm-256 index.
- Keep contrast between text and background at or above the levels of the default palette.
