# RustCmdTab

A small macOS window switcher written in Rust. Unlike the built-in app-only
`Cmd+Tab`, it lists every on-screen window individually and takes over
`Cmd+Tab` with its own overlay.

- Lists individual windows, including minimized and other-Space windows.
- `Cmd+Tab` / `Cmd+Shift+Tab` to open and cycle windows.
- `Tab` / `Up` / `Down` to navigate, `Enter` to switch, `Esc` to cancel.
- `Cmd+T` expands browser tabs via Accessibility (Firefox, Chromium/Electron).
- `Cmd+W` close window, `Cmd+M` minimize, `Cmd+Q` quit app.
- Type to filter; press `Up` at the top row to focus search.
- Menu bar status item with Show Switcher, Launch at Login, Quit.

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

The app requires **both** permissions for the installed app:

- System Settings → Privacy & Security → Accessibility
- System Settings → Privacy & Security → Input Monitoring

Grant both to `/Applications/RustCmdTab.app`, then relaunch:

```bash
open -a "RustCmdTab"
```

On first launch, the app prompts for missing permissions and opens the
relevant System Settings pane.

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
