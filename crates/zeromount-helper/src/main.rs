// SPDX-License-Identifier: MIT
//! Root helper of ZeroMount, run by the app through `sudo -S` (and by a systemd timer for the automatic unmount).
//! It drives the USB gadget and the files drive, which need root. It prints one JSON line and exits 0 when it
//! understood the request, whatever the outcome; the app reads `ok` and `error`.
//!
//!   zeromount-helper mount [--image NAME] [--mode disk|cdrom] [--rw] [--files] [--minutes N] [--attach-shared]
//!   zeromount-helper unmount [--attach-shared]
//!   zeromount-helper keep
//!   zeromount-helper drive-create --format fat32|exfat --size-mb N [--attach-shared]
//!   zeromount-helper sync [--attach-shared]        (attach or detach the shared folder)
//!
//! The user is SUDO_UID, or --user-id when a timer runs it. Images are named relative to ~/zeromount/images and
//! resolved there; nothing outside that folder can be presented.

use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;
use zeromount_core::config::DriveFormat;
use zeromount_core::gadget::{self, MountRequest};
use zeromount_core::images::{self, Mode};
use zeromount_core::paths::{Sys, UserDirs, HELPER};
use zeromount_core::drive;

const TIMER_UNIT: &str = "zeromount-auto";

struct User {
    uid: u32,
    gid: u32,
    dirs: UserDirs,
}

/// uid, gid and home of a user from the text of /etc/passwd.
fn passwd_entry(passwd: &str, uid: u32) -> Option<(u32, PathBuf)> {
    passwd.lines().find_map(|l| {
        let f: Vec<&str> = l.split(':').collect();
        if f.len() >= 6 && f[2].parse() == Ok(uid) {
            Some((f[3].parse().ok()?, PathBuf::from(f[5])))
        } else {
            None
        }
    })
}

fn arg_value(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn user(args: &[String]) -> Result<User, String> {
    let uid: u32 = arg_value(args, "--user-id")
        .or_else(|| std::env::var("SUDO_UID").ok())
        .and_then(|s| s.parse().ok())
        .ok_or("run it through sudo from the device user's account")?;
    if uid == 0 {
        return Err("run it through sudo from the device user's account".into());
    }
    let passwd = std::fs::read_to_string("/etc/passwd").map_err(|e| e.to_string())?;
    let (gid, home) = passwd_entry(&passwd, uid).ok_or("unknown user")?;
    Ok(User { uid, gid, dirs: UserDirs::new(&home) })
}

fn systemctl(args: &[&str]) {
    let _ = Command::new("systemctl").args(args).output();
}

fn stop_timer() {
    systemctl(&["stop", &format!("{TIMER_UNIT}.timer"), &format!("{TIMER_UNIT}.service")]);
    systemctl(&["reset-failed", &format!("{TIMER_UNIT}.service")]);
}

fn start_timer(minutes: u32, u: &User, attach_shared: bool) -> Result<(), String> {
    stop_timer();
    if minutes == 0 {
        return Ok(());
    }
    let mut cmd = Command::new("systemd-run");
    cmd.args(["--quiet", "--collect", &format!("--unit={TIMER_UNIT}"), &format!("--on-active={minutes}m"), HELPER, "unmount", "--user-id", &u.uid.to_string()]);
    if attach_shared {
        cmd.arg("--attach-shared");
    }
    match cmd.output() {
        Ok(o) if o.status.success() => Ok(()),
        _ => Err("could not start the auto-unmount timer".into()),
    }
}

/// Attaches the files drive at the shared folder when that is safe and wanted, else releases it.
fn sync_shared(u: &User, attach_shared: bool, mounted_files: bool) {
    let shared = u.dirs.shared();
    if attach_shared && !mounted_files {
        let _ = drive::attach(&u.dirs.files_drive(), &shared, u.uid, u.gid);
    } else {
        let _ = drive::detach(&shared);
    }
}

fn chown(path: &std::path::Path, uid: u32, gid: u32) {
    use std::os::unix::ffi::OsStrExt;
    if let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) {
        // SAFETY: valid C string; failure is harmless (the file stays root's).
        unsafe { libc_chown(c.as_ptr(), uid, gid) };
    }
}

extern "C" {
    #[link_name = "chown"]
    fn libc_chown(path: *const std::os::raw::c_char, uid: u32, gid: u32) -> i32;
}

fn run(args: &[String]) -> Result<Value, String> {
    // SAFETY: geteuid has no preconditions.
    if unsafe { geteuid() } != 0 {
        return Err("the helper must run as root".into());
    }
    let sys = Sys::default();
    let u = user(args)?;
    let attach_shared = flag(args, "--attach-shared");
    match args.first().map(String::as_str) {
        Some("mount") => {
            let minutes: u32 = arg_value(args, "--minutes").and_then(|s| s.parse().ok()).unwrap_or(0);
            let image = match arg_value(args, "--image") {
                Some(name) => {
                    let path = images::resolve(&u.dirs.images(), &name)?;
                    let mode = match arg_value(args, "--mode") {
                        Some(m) => Mode::parse(&m).ok_or("invalid mode")?,
                        None => images::default_mode(&path),
                    };
                    Some((path, mode, flag(args, "--rw")))
                }
                None => None,
            };
            let files = flag(args, "--files");
            let files_drive = if files {
                drive::detach(&u.dirs.shared())?; // a computer is about to own the filesystem
                let f = u.dirs.files_drive();
                if !f.is_file() {
                    return Err("the files drive has not been created".into());
                }
                Some(f)
            } else {
                None
            };
            if let Err(e) = gadget::mount(&sys, &MountRequest { image, files_drive, auto_minutes: minutes }) {
                sync_shared(&u, attach_shared, false);
                return Err(e.to_string());
            }
            if let Err(e) = start_timer(minutes, &u, attach_shared) {
                return Ok(json!({"ok": true, "warning": e}));
            }
            Ok(json!({"ok": true}))
        }
        Some("unmount") => {
            stop_timer();
            gadget::unmount(&sys).map_err(|e| e.to_string())?;
            sync_shared(&u, attach_shared, false);
            Ok(json!({"ok": true}))
        }
        Some("keep") => {
            if gadget::mounted(&sys).is_none() {
                return Err("nothing is mounted".into());
            }
            stop_timer();
            std::fs::write(sys.timer_off(), "").map_err(|e| e.to_string())?;
            Ok(json!({"ok": true}))
        }
        Some("drive-create") => {
            let mounted = gadget::mounted(&sys);
            if mounted.as_ref().is_some_and(|m| m.files_drive) {
                return Err("the files drive is mounted; unmount first".into());
            }
            let format = arg_value(args, "--format").and_then(|f| DriveFormat::parse(&f)).ok_or("invalid format")?;
            let size: u32 = arg_value(args, "--size-mb").and_then(|s| s.parse().ok()).ok_or("invalid size")?;
            let file = u.dirs.files_drive();
            drive::detach(&u.dirs.shared())?;
            let made = drive::create(&file, format, size);
            if made.is_ok() {
                chown(&file, u.uid, u.gid);
            }
            sync_shared(&u, attach_shared, false);
            let info = made?;
            Ok(json!({"ok": true, "format": info.format.as_str(), "size_mb": info.size_mb}))
        }
        Some("sync") => {
            let files = gadget::mounted(&sys).is_some_and(|m| m.files_drive);
            sync_shared(&u, attach_shared, files);
            Ok(json!({"ok": true}))
        }
        _ => Err("unknown command".into()),
    }
}

extern "C" {
    fn geteuid() -> u32;
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let reply = match run(&args) {
        Ok(v) => v,
        Err(e) => json!({"ok": false, "error": e}),
    };
    println!("{reply}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwd_lookup() {
        let p = "root:x:0:0:root:/root:/bin/bash\nsukoshi:x:1000:1000:Suko,,,:/home/sukoshi:/bin/bash\n";
        assert_eq!(passwd_entry(p, 1000), Some((1000, PathBuf::from("/home/sukoshi"))));
        assert_eq!(passwd_entry(p, 0), Some((0, PathBuf::from("/root"))));
        assert_eq!(passwd_entry(p, 1001), None);
        assert_eq!(passwd_entry("broken", 1), None);
    }

    #[test]
    fn args() {
        let a: Vec<String> = ["mount", "--image", "x.iso", "--rw"].iter().map(|s| s.to_string()).collect();
        assert_eq!(arg_value(&a, "--image").as_deref(), Some("x.iso"));
        assert_eq!(arg_value(&a, "--mode"), None);
        assert!(flag(&a, "--rw") && !flag(&a, "--files"));
    }
}
