# Future option: remote-token AX enumeration for other-Space window titles

## Context

RustCmdTab lists windows across Spaces, but `AXWindows` only reports the current
Space. The current title enrichment in `src/window_actions.rs` combines:

- `AXWindows` — windows in the current Space
- `AXMainWindow` — the app's main window, even on another Space
- `AXFocusedWindow` — the app's focused window, even on another Space

This covers the common case (including a full-screen Firefox window on another
Space) without extra IPC. In testing, all discovered windows received real
titles.

## Remaining edge case

An application with **multiple non-main windows** on other Spaces may still show
`<untitled>` if `AXWindows` omits them and neither `AXMainWindow` nor
`AXFocusedWindow` points to them.

## Possible fallback: `_AXUIElementCreateWithRemoteToken`

macOS has no public window-ID → `AXUIElement` lookup. A private API,
`_AXUIElementCreateWithRemoteToken`, can construct an accessibility element from
a guessed `AXUIElementID`.

The token used by alt-tab-macos is a 20-byte `CFData`:

- bytes `0..4`: `pid_t` of the owning application
- bytes `4..8`: zero
- bytes `8..12`: magic `0x636f636f` (`"coco"`)
- bytes `12..20`: `AXUIElementID` (`u64`, native byte order)

A scan reuses one mutable token buffer, rewrites only the ID field, creates a
candidate element, reads `_AXUIElementGetWindow`, and checks that the role is
`AXWindow` (descendants can report their containing window's ID), then reads the
title/minimized state. Stop when all missing window IDs for that app are found.

## Cost and risks

- `AXUIElementID` is a sparse 64-bit space. There is no indexing or binary
  search; scans are sequential from 0 or from an anchor ID.
- Rough cost from alt-tab-macos's measurements: thousands of candidates per
  250ms budget for a responsive app, roughly 0.1–0.25ms per candidate in AX IPC.
- Long-lived apps (e.g. Finder) can have IDs beyond a 250ms scan window, so a
  scan may need to resume across budgets.
- An unresponsive app blocks each candidate until the AX messaging timeout.
- Scanning several apps serially can add hundreds of milliseconds to seconds.
- These are private, unsupported APIs and may break across macOS releases.
- The scan wakes the target app's accessibility implementation and generates
  real Mach IPC traffic.

## Design constraints if implemented later

Do **not** run this synchronously on the Cmd+Tab or selection path.

- Only scan apps that still have untitled other-Space windows after normal AX
  enrichment.
- Run on a background thread with cached results and resumable scans.
- Cap total work per cycle (e.g. 50–250ms per unresolved app) and AX messaging
  timeout (e.g. 0.2–0.5s).
- Prefer anchoring scans near known element IDs instead of always starting at 0.
- Skip hung/unresponsive apps and cache negative results with an expiry.
- Keep the current `AXMainWindow` / `AXFocusedWindow` fast path first.

## References

- alt-tab-macos: `src/macos/api-wrappers/AXUIElement.swift`
  (`bruteForceElements`, `windowsByBruteForce`)
- alt-tab-macos: `src/windowserver/WindowElementAcquisition.swift`
- RustCmdTab: `src/window_actions.rs`, `src/window_server.rs`,
  `src/platform_ax.rs`
