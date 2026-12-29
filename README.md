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

### Project layout

- `src/app.rs`, `src/event_tap.rs` — CLI, startup, global `Cmd+Tab` event tap, and key routing.
- `src/switcher_controller.rs`, `src/switcher_model.rs` — overlay state, filtering, selection, and row actions.
- `src/windows.rs`, `src/window_server.rs`, `src/window_actions.rs` — window enumeration, SkyLight Space metadata, and AX window actions.
- `src/tab_service.rs`, `src/tab_actions.rs` — browser tab discovery, caching, and background preload.
- `src/ui/overlay_*.rs` — AppKit overlay view, row controls, text styling, and contrast/truncation helpers.
- `src/mru.rs`, `src/platform_ax.rs`, `src/native_hotkeys.rs` — MRU ordering, low-level AX helpers, and Dock hotkey suppression.

### Build, lint, and tests

```bash
# Fast compile check for the app and the window-probe binary
cargo check --bin RustCmdTab
cargo check --bin wt-list

# Include the diagnostics-only CLI (--dump-ax)
cargo check --bin RustCmdTab --features diagnostics

# Lint and test
cargo clippy --bin RustCmdTab --bin wt-list
cargo test --bin RustCmdTab

# Build the release binary used by scripts/package.sh
cargo build --bin RustCmdTab --release
```

### Probes and diagnostics

```bash
# Probe: list individual windows discovered by the app
cargo run --bin wt-list

# Dump Firefox windows and Accessibility tab titles (Accessibility required)
"/Applications/RustCmdTab.app/Contents/MacOS/RustCmdTab" --dump-tabs

# Build with diagnostics and dump the first Firefox window's AX tree shape
cargo build --bin RustCmdTab --features diagnostics
./target/debug/RustCmdTab --dump-ax

# Restore Dock's native Cmd+Tab symbolic hotkeys if a dev run was killed hard
"/Applications/RustCmdTab.app/Contents/MacOS/RustCmdTab" --restore-native-hotkeys
```

### Debug logging and running the installed app

```bash
# Remove old logs, then launch the installed app with debug logging enabled
rm -f /tmp/rust-cmd-tab.log
ALT_TAB_DEBUG=1 "/Applications/RustCmdTab.app/Contents/MacOS/RustCmdTab"

# Follow the debug log in another terminal
tail -f /tmp/rust-cmd-tab.log
```

Debug logs are written to `/tmp/rust-cmd-tab.log` whenever `ALT_TAB_DEBUG` is
set (any non-empty value). TCC permissions are bound to the installed bundle
identity/path, so prefer running `/Applications/RustCmdTab.app` for
Accessibility/Input Monitoring tests; running `cargo run --bin RustCmdTab`
directly may trigger separate permission grants.

### Packaging, signing, and icons

```bash
# Build, package, sign, install to /Applications, and open Accessibility settings
./scripts/install.sh

# Build and package only -> dist/RustCmdTab.app
./scripts/package.sh release
./scripts/package.sh debug

# Override the signing identity used by package.sh
CODESIGN_IDENTITY="RustCmdTab Dev" ./scripts/package.sh release

# Create the local self-signed cert that keeps TCC grants stable across rebuilds
./scripts/create-dev-cert.sh

# Regenerate macos/AppIcon.icns from macos/AppIcon.png
./scripts/generate-icon.sh

# Verify a packaged bundle
codesign --verify --deep --strict --verbose=2 dist/RustCmdTab.app
plutil -lint macos/Info.plist
```

If TCC permissions become stale during development, reset them and re-grant in
System Settings:

```bash
tccutil reset Accessibility com.brunoorsier.rustcmdtab
tccutil reset ListenEvent com.brunoorsier.rustcmdtab
```

### SonarCloud

```bash
# Fetch open/confirmed SonarCloud issues
./scripts/sonar-issues.sh

# Filter by quality or override the project (optional SONARQUBE_TOKEN for private/auth requests)
SONAR_QUALITY=MAINTAINABILITY ./scripts/sonar-issues.sh
SONAR_PROJECT=BrunoO_RustCmdTab ./scripts/sonar-issues.sh
```

### Releases

Releases are built by `.github/workflows/release.yml` on `v*` tags and publish
`RustCmdTab-<version>-macOS-<arch>.zip` plus a `.sha256` file.

```bash
# Bump Cargo.toml, Cargo.lock, and macos/Info.plist first, then commit and tag:
git tag -a vX.Y.Z -m "RustCmdTab X.Y.Z"
git push origin vX.Y.Z

# Optional: trigger the workflow manually or inspect runs
gh workflow run release.yml -f tag=vX.Y.Z
gh run list --workflow=Release
gh run watch
```
