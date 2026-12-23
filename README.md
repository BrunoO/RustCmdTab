# RustCmdTab

[SonarCloud project](https://sonarcloud.io/project/issues?id=BrunoO_RustCmdTab)

A small macOS window switcher written in Rust. Unlike the built-in app-only
`Cmd+Tab`, it lists every on-screen window individually and takes over
`Cmd+Tab` with its own overlay.

- Lists individual windows, including minimized and other-Space windows.
- `Cmd+Tab` / `Cmd+Shift+Tab` (or `Option+Tab`) to open and cycle windows.
- `Tab` / `Up` / `Down` to navigate, `Enter` to switch, `Esc` to cancel.
- Type anywhere to filter windows and browser tabs; matching text is highlighted.
- Browser tabs are preloaded in the background, with tab counts shown on window rows.
- `Left` / `Right` collapses/expands tabs; `Cmd+T` also expands browser tabs.
- `1`–`9`, `Home`/`End`, `PageUp`/`PageDown` for quick navigation.
- `Cmd+W` closes the selected tab or window, `Cmd+M` minimizes, `Cmd+Q` quits the app.
- Menu bar status item with Show Switcher, Launch at Login, About/Shortcuts, Permissions, Quit.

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

## Development

```bash
cargo check --bin RustCmdTab
cargo run --bin wt-list     # probe: list individual windows
ALT_TAB_DEBUG=1 "/Applications/RustCmdTab.app/Contents/MacOS/RustCmdTab"
```

Debug logs are written to `/tmp/rust-cmd-tab.log` when `ALT_TAB_DEBUG` is set.
