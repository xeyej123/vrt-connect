# System Tray

`vrt.exe` owns the notification-area icon. The tray thread, the TUI, the session
and the core all live in one process, so hiding the window never interrupts the
VPN and never starts a second core.

## What it shows

- **Icon** - the brand mark from `assets/vrt.ico`, taken from the executable's own
  resources, with a small color badge: success tone when connected, warning tone
  while connecting or disconnecting, muted when offline. The badge colors come
  from the active theme, so the tray follows the palette the user selected.
- **Tooltip** - `VRT Connect`, the active server and the connection state.
- **Menu** - Show VRT Connect, Connect or Disconnect, the active server as a
  disabled information line, and Exit.

Labels follow the UI language (English/Russian) and are rebuilt when the
language, the theme or the session state changes.

## Behaviour

| Action | Result |
| --- | --- |
| Double click or left click on the icon | The existing window is restored. No new TUI instance is created. |
| Minimize the terminal window (Minimize to Tray on) | The window is hidden into the tray. The session keeps running. |
| `H` in the TUI | Hide the window into the tray explicitly. |
| `Q`, `Ctrl+C` (Close to Tray on, session active) | The client hides into the tray instead of exiting. |
| Exit in the menu | Disconnect through the normal shutdown path, restore routes, DNS and WFP state, remove the icon, then exit. |
| Explorer restarts | The `TaskbarCreated` broadcast re-adds the icon. |
| A second `vrt.exe` is started | The running window is shown and the second process exits with the single-instance message. |

While the window is hidden the client paints nothing: no frames are rendered and
nothing is written to the terminal. The tray thread blocks in `GetMessageW`, and
state changes are pushed to it with `PostMessageW`, so there is no polling loop
and no timer anywhere in the feature.

## Which window is controlled

`vrt-shell-windows::terminal` resolves the visible host window:

- **ConHost** - `GetConsoleWindow()` is the visible window, so it is used directly.
- **Windows Terminal** - the console's pseudoconsole window is invisible and
  hiding it would do nothing. The frame window is located by its window class,
  the owning process name (`WindowsTerminal.exe`) and the `VRT Connect` title that
  the window launcher sets. Hiding that window hides the whole terminal window;
  the launcher opens VRT in its own window for exactly this reason.
- **Any other host** - if no window can be identified, the tray still reports
  state and offers Connect/Disconnect/Exit, and the client says so in the log
  instead of pretending the window can be hidden.

## Close to Tray and the terminal's own close button

A console application cannot intercept the close button of its terminal host. The
host owns that window, sends the process a `CTRL_CLOSE_EVENT` and terminates it;
there is no supported way for the client to cancel that. With Close to Tray
enabled, the client's own quit action hides the window instead of exiting;
pressing the terminal's X still disconnects cleanly, which is the safe behaviour
and is stated in the Settings hint.

## Diagnostics

```
vrt tray-preview <dir>     # hidden development command
```

Writes the composed bitmap for every state (`brand`, `offline`, `pending`,
`online`) at the current shell icon size, so the badge can be inspected instead
of assumed. It uses the theme from the saved settings.

## Limits

- Windows only. On other platforms the same API returns `Unsupported`.
- The icon is requested at the shell's small-icon size. Windows may hand back the
  nearest frame it keeps (32 px on this host), so the dot is sized in proportion
  to the decoded frame instead of a fixed pixel count. `WM_SETTINGCHANGE`
  rebuilds the frames when the DPI changes.
- Minimize detection uses a WinEvent hook on the host process. Some hosts report
  the minimize on a window VRT does not recognize; the `H` hotkey always works.
- Hiding a Windows Terminal window hides that window, so tabs dragged into it are
  hidden with it.
