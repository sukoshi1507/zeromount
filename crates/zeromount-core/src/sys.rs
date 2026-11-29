// SPDX-License-Identifier: MIT
//! The few calls into libc that the core needs, each behind a safe function with its invariants written down.
//! Nothing else in this crate uses `unsafe` (the helper and the font mapping keep their own, documented where they are).

use std::ffi::CString;
use std::fs::File;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

/// Seconds since boot, suspend included; unlike the wall clock it survives time changes.
pub fn uptime() -> f64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `ts` is a valid, writable `timespec` for the whole call; CLOCK_BOOTTIME is a valid clock id.
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) };
    ts.tv_sec as f64 + ts.tv_nsec as f64 / 1e9
}

/// Bytes a normal user can still write on the file system holding `path`, or None if it cannot be asked.
pub fn free_bytes(path: &Path) -> Option<u64> {
    let c = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `statvfs` is a plain C struct of integers; all-zero is a valid value for it.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid NUL-terminated string that outlives the call, and `st` is a valid out parameter.
    (unsafe { libc::statvfs(c.as_ptr(), &mut st) } == 0).then(|| st.f_bavail as u64 * st.f_frsize as u64)
}

/// A write lock over the whole file, for an open-file-description lock request.
fn whole_file_lock() -> libc::flock {
    // SAFETY: `flock` is a plain C struct of integers; all-zero is a valid starting value.
    let mut fl: libc::flock = unsafe { std::mem::zeroed() };
    fl.l_type = libc::F_WRLCK as _;
    fl.l_whence = libc::SEEK_SET as _;
    fl.l_start = 0;
    fl.l_len = 0; // to the end of the file
    fl.l_pid = 0; // must be 0 for open-file-description locks
    fl
}

/// True when some open file description holds a lock on `file`. It only *asks* (`F_OFD_GETLK`): it never takes the
/// lock, not even for an instant, so looking cannot make a starting owner believe another one is running.
pub fn lock_is_held(file: &File) -> bool {
    let mut fl = whole_file_lock();
    // SAFETY: the descriptor is valid for as long as `file` is borrowed, `fl` is a properly initialised `flock`, and
    // F_OFD_GETLK only reads lock state into it.
    let ok = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_OFD_GETLK, &mut fl) } == 0;
    ok && i32::from(fl.l_type) != libc::F_UNLCK
}

/// Tries to take the lock on `file` without waiting (`F_OFD_SETLK`). It lasts as long as `file` stays open, and goes
/// with the process if it dies. False when someone else holds it.
pub fn try_lock(file: &File) -> bool {
    let fl = whole_file_lock();
    // SAFETY: the descriptor is valid for as long as `file` is borrowed and `fl` is properly initialised; the call
    // fails at once instead of blocking.
    unsafe { libc::fcntl(file.as_raw_fd(), libc::F_OFD_SETLK, &fl) == 0 }
}

/// Makes the child process get SIGKILL from the kernel when the thread that started it dies (`PR_SET_PDEATHSIG`), so
/// that a killed worker never leaves a program running behind it.
pub fn die_with_parent(cmd: &mut Command) {
    // SAFETY: the closure runs between fork and exec and only calls `prctl`, which is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_runs_and_free_space_is_known() {
        let a = uptime();
        assert!(a > 0.0 && uptime() >= a);
        let dir = tempfile::tempdir().unwrap();
        assert!(free_bytes(dir.path()).is_some_and(|n| n > 0));
        assert_eq!(free_bytes(Path::new("/definitely/not/here")), None);
    }

    #[test]
    fn a_lock_is_seen_by_others_but_asking_never_takes_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("l");
        let open = || std::fs::OpenOptions::new().create(true).read(true).write(true).truncate(false).open(&path).unwrap();
        let (a, b) = (open(), open());
        assert!(!lock_is_held(&a), "free at first");
        assert!(!lock_is_held(&b), "asking did not take it");
        assert!(try_lock(&a));
        assert!(lock_is_held(&b), "another description sees it");
        assert!(!try_lock(&b), "and cannot take it");
        drop(a);
        assert!(!lock_is_held(&b), "it goes when the holder closes the file");
        assert!(try_lock(&b));
    }

    #[test]
    fn a_child_dies_with_its_parent_marker_set_without_breaking_spawn() {
        let mut c = Command::new("true");
        die_with_parent(&mut c);
        assert!(c.status().unwrap().success());
    }
}
