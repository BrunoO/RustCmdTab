//! Development diagnostics behind explicit CLI flags.

use crate::{accessibility, windows};

/// Dump tabs exposed via Accessibility for running Firefox windows.
pub fn dump_tabs() {
    let wins = windows::list_windows();
    for w in wins
        .iter()
        .filter(|w| w.owner.to_lowercase().contains("firefox"))
    {
        eprintln!(
            "window pid={} id={} owner={} title={:?}",
            w.pid, w.id, w.owner, w.title
        );
        let tabs = accessibility::ax_window_tabs(w.pid, w.id);
        eprintln!("  tabs={}", tabs.len());
        for t in tabs {
            eprintln!("    [{}] {:?} active={}", t.index, t.title, t.active);
        }
    }
}

/// Dump a Firefox AX tree shape. Built only with `--features diagnostics`.
#[cfg(feature = "diagnostics")]
pub fn dump_ax() {
    let wins = windows::list_windows();
    for w in wins
        .iter()
        .filter(|w| w.owner.to_lowercase().contains("firefox"))
        .take(1)
    {
        eprintln!(
            "AX dump for pid={} id={}:\n{}",
            w.pid,
            w.id,
            accessibility::ax_debug_tree(w.pid, w.id)
        );
    }
}
