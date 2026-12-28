# RustCmdTab

[SonarCloud project](https://sonarcloud.io/project/issues?id=BrunoO_RustCmdTab)

A small macOS window switcher written in Rust. Unlike the built-in app-only
`Cmd+Tab`, it lists every on-screen window individually and takes over
`Cmd+Tab` with its own overlay.

- Lists individual windows, including minimized and other-Space windows.
- Shows browser tab counts and preloads tab metadata in the background.
- Highlights matching text and searches both windows and browser tabs.
- Recent-window ordering: the focused window is placed first, so the default
  selection starts on the next window.
- Menu bar status item with Show Switcher, Launch at Login, About/Shortcuts,
  Permissions, and Quit.

## Keyboard shortcuts

### Open the switcher

| Key | Action |
| --- | --- |
| `Cmd+Tab` | Open the switcher forward |
| `Cmd+Shift+Tab` | Open reverse |

Releasing the trigger modifier commits the current selection unless the
overlay is sticky (search focused / tabs expanded) or a filter is active.

### Navigate and switch

| Key | Action |
| --- | --- |
| `Tab` / `Down` | Next row |
| `Shift+Tab` / `Up` | Previous row |
| `1`–`9` | Jump to visible row 1–9 when no filter is active |
| `Home` / `End` | First / last row |
| `PageUp` / `PageDown` | Move one page up / down |
| `Enter` / keypad `Enter` | Switch to selected window or tab |
| `Esc` | Clear filter, or close the overlay if no filter |
| `Backspace` | Delete the last filter character |

### Tabs and window actions

| Key | Action |
| --- | --- |
| `Right` | Expand tabs for the selected window |
| `Left` | Collapse expanded tabs and return to the parent window row |
| `Cmd+T` | Toggle/expand tabs for the selected window |
| `Cmd+W` | Close selected tab; close window only when a window row is selected |
| `Cmd+M` | Minimize / unminimize selected window |
| `Cmd+Q` | Quit the selected app |

### Filter and mouse

- Type anywhere while the overlay is open to filter windows and browser tabs.
- Typing while still holding `Cmd` from `Cmd+Tab` also works, except for
  `Cmd+W/M/Q/T` shortcuts.
- Matching text is highlighted in window and tab rows.
- Click a row to switch to it.
- Click the search field to focus search/sticky mode.
- Click the `×` button or press `Esc` to clear the filter.
- Press `Up` on the first row to focus the search field.

## Build & install

Requirements: macOS, Rust (Cargo), Xcode command-line tools (`iconutil`,
`codesign`, `sips`).

```bash
cd RustCmdTab
./scripts/install.sh
```

The script builds the release binary, generates the app icon, signs the app
with a local self-signed development certificate (created automatically if
missing), and installs it to:

```text
/Applications/RustCmdTab.app
```

### Permissions

RustCmdTab requires two permissions for the installed app:

- **Accessibility** — on macOS 27.3+ this appears as **System & App Protection Override**
- **Input Monitoring** — needed for the global keyboard event tap

Grant both to `/Applications/RustCmdTab.app`, then relaunch:

```bash
open -a "RustCmdTab"
```

On first launch, the app prompts for missing permissions and opens the
relevant System Settings pane.

#### Why the broad permission is required

The current Cmd+Tab takeover mode needs macOS to allow observing and
controlling other applications:

- An active HID `CGEventTap` intercepts and swallows `Cmd+Tab`.
- Dock's symbolic `Cmd+Tab` shortcut is disabled while RustCmdTab is running
  and restored on exit.
- `AXUIElement` is used to raise and unminimize a specific window, close or
  minimize windows, and inspect browser tabs.

On macOS 27.3, apps that observe or control other apps were moved from the
old Accessibility list to **System & App Protection Override**. Its warning
sheet lists every capability that permission could technically grant, such as
access to Messages, Mail, Photos, Safari, browsing history, and keyboard
input. Those are generic capabilities of the permission, not separate
permissions RustCmdTab requests. RustCmdTab only uses Accessibility to read
window/UI metadata for window switching and tab selection; it does not access
browsing history, Mail, Messages, Photos, or other unrelated data.

macOS does not provide a narrower “window management only” or read-only
Accessibility permission. The scoped **Choose Apps** option limits which apps
can be controlled, but it does not deliver global keyboard events to a
filtering event tap, so it cannot support the global Cmd+Tab takeover. A
reduced mode without Cmd+Tab override or per-window Accessibility features
could use a smaller permission set, but the current mode requires the broader
approval.

### Build manually

```bash
cargo build --bin RustCmdTab --release
./scripts/package.sh release
```

The packaged app is created at `dist/RustCmdTab.app`.

## Known limitations

### `<untitled>` windows on other Spaces

RustCmdTab intentionally uses only **Accessibility** and **Input Monitoring**
and does not request **Screen Recording**. Without Screen Recording, macOS
does not expose `CGWindowName` / WindowServer titles for other applications,
and Accessibility's `AXWindows` only reports the current Space.

RustCmdTab enriches other-Space windows through `AXMainWindow` and
`AXFocusedWindow`, so an app's main/focused window on another Space usually
shows its title. However, an app with multiple **non-main** windows on another
Space can still display `<untitled>` for those windows. They remain listed and
selectable, and their title is picked up once they become the app's
main/focused window or are visited.

Using Screen Recording would expose WindowServer titles and enable window
previews, but RustCmdTab deliberately avoids that broader permission. The
alternative remote-token AX enumeration fallback is documented in
[`docs/remote-token-ax-enumeration.md`](docs/remote-token-ax-enumeration.md).

## Development

```bash
cargo check --bin RustCmdTab
cargo run --bin wt-list     # probe: list individual windows
ALT_TAB_DEBUG=1 "/Applications/RustCmdTab.app/Contents/MacOS/RustCmdTab"
```

Debug logs are written to `/tmp/rust-cmd-tab.log` when `ALT_TAB_DEBUG` is set.
