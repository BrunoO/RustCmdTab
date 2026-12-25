//! Single-instance enforcement using an advisory lock file.

use std::io::Write;

pub(crate) struct SingleInstanceLock {
    _file: std::fs::File,
}

pub(crate) fn acquire() -> Result<SingleInstanceLock, String> {
    use std::os::unix::io::AsRawFd;
    let path = "/tmp/com.brunoorsier.rustcmdtab.lock";
    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(true)
        .open(path)
        .map_err(|e| format!("open lock {}: {}", path, e))?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        return Err(format!("another instance is already running ({})", err));
    }
    // Write PID for debugging (advisory only; flock is the real lock).
    let mut f = &file;
    let _ = write!(f, "{}", std::process::id());
    let _ = f.flush();
    Ok(SingleInstanceLock { _file: file })
}
