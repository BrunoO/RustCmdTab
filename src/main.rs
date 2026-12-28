//! Probe: enumerate every on-screen window on macOS using Core Graphics.
//!
//! Run:
//!   cargo run --bin wt-list
//!
//! Output lists every on-screen window individually (not grouped by app):

#[allow(dead_code)]
mod window_server;
#[allow(dead_code)]
mod windows;

fn main() {
    let windows = windows::list_windows();
    println!("Found {} on-screen window(s)\n", windows.len());
    for (idx, w) in windows.iter().enumerate() {
        let title = if w.title.is_empty() {
            "<untitled>".to_string()
        } else {
            format!("\"{}\"", w.title)
        };
        println!(
            "[{:>2}] {:<22} — {}",
            idx, w.owner, title
        );
    }
}
