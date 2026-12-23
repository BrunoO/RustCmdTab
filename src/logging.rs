//! Minimal debug logger controlled by `ALT_TAB_DEBUG`.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

static DEBUG: AtomicBool = AtomicBool::new(false);

pub fn init_from_env() {
    DEBUG.store(std::env::var_os("ALT_TAB_DEBUG").is_some(), Ordering::Relaxed);
}

pub fn enabled() -> bool {
    DEBUG.load(Ordering::Relaxed)
}

pub fn log(msg: &str) {
    if !enabled() {
        return;
    }
    eprintln!("[rust-cmd-tab] {}", msg);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("/tmp/rust-cmd-tab.log")
    {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let _ = writeln!(f, "[{}] {}", ts, msg);
    }
}
