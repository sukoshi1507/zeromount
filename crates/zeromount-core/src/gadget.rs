// SPDX-License-Identifier: MIT
//! USB mass-storage gadget through configfs. `status` only reads and works as any user; `mount` and `unmount`
//! need root and are run by the helper. The gadget lives in the kernel, so a mount outlasts the app.

use crate::images::Mode;
use crate::paths::Sys;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The OS image runs its own gadget (adb) on the controller, managed by these services. Only one gadget can be
/// bound at a time, so they are stopped while an image is mounted and started again on unmount.
pub const VENDOR_UNITS: [&str; 2] = ["cardputer-adb-hotplug.service", "adbd.service"];

#[derive(Debug, PartialEq, Eq)]
pub struct GadgetError(pub String);

impl std::fmt::Display for GadgetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn err<T: ToString>(s: T) -> GadgetError {
    GadgetError(s.to_string())
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).map(|s| s.trim().to_owned()).unwrap_or_default()
}

fn write(path: impl AsRef<Path>, value: impl std::fmt::Display) -> std::io::Result<()> {
    fs::write(path, format!("{value}\n"))
}

pub fn find_udc(sys: &Sys) -> Option<String> {
    let mut names: Vec<String> = fs::read_dir(&sys.udc_class).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names.into_iter().next()
}

/// Devices on the unit's own USB bus. The internal hub is only connected to the SoC when the Host/Slave switch is
/// set to Host, so any device here means the port cannot act as a drive.
pub fn host_devices(sys: &Sys) -> Vec<String> {
    let Ok(rd) = fs::read_dir(&sys.usb_devices) else { return Vec::new() };
    let mut found: Vec<String> = rd
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with("usb") && e.path().join("idVendor").exists())
        .map(|e| format!("{}:{}", read(e.path().join("idVendor")), read(e.path().join("idProduct"))))
        .collect();
    found.sort();
    found
}

/// Seconds since boot, suspend included; unlike the wall clock it survives time changes.
pub fn uptime() -> f64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `ts` is a valid out parameter.
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) };
    ts.tv_sec as f64 + ts.tv_nsec as f64 / 1e9
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mounted {
    pub path: String,
    pub mode: Mode,
    pub writable: bool,
    pub files_drive: bool,
    /// The computer ejected every unit: unmounting cannot interrupt it.
    pub ejected: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub udc: Option<String>,
    pub udc_state: String,
    /// The Host/Slave switch is on Host: the port cannot act as a drive.
    pub host_switch: bool,
    pub mounted: Option<Mounted>,
    pub mounted_secs: Option<f64>,
    pub auto_minutes: u32,
    pub timer_off: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Presented {
    path: String,
    files_drive: bool,
}

fn presented(sys: &Sys) -> Vec<Presented> {
    let Ok(v) = serde_json::from_str::<Value>(&read(sys.presented())) else { return Vec::new() };
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|e| Some(Presented { path: e["path"].as_str()?.to_owned(), files_drive: e["files"].as_bool().unwrap_or(false) }))
                .collect()
        })
        .unwrap_or_default()
}

/// What is being presented: the image, if any, and whether the files drive is.
pub fn mounted(sys: &Sys) -> Option<Mounted> {
    let func = sys.function();
    if !func.is_dir() {
        return None;
    }
    let mut luns: Vec<PathBuf> = fs::read_dir(&func).ok()?.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("lun."))).collect();
    luns.sort();
    let pres = presented(sys);
    let mut m = Mounted { path: String::new(), mode: Mode::Disk, writable: false, files_drive: false, ejected: false };
    let mut in_use = 0;
    for (n, lun) in luns.iter().enumerate() {
        let current = read(lun.join("file"));
        let known = pres.get(n);
        let path = if current.is_empty() { known.map(|p| p.path.clone()).unwrap_or_default() } else { current.clone() };
        if path.is_empty() {
            continue;
        }
        in_use += usize::from(!current.is_empty());
        if known.is_some_and(|p| p.files_drive) {
            m.files_drive = true;
        } else {
            m.path = path;
            m.mode = if read(lun.join("cdrom")) == "1" { Mode::Cdrom } else { Mode::Disk };
            m.writable = read(lun.join("ro")) == "0";
        }
    }
    m.ejected = !pres.is_empty() && in_use == 0;
    Some(m)
}

pub fn status(sys: &Sys) -> Status {
    let udc = find_udc(sys);
    let udc_state = udc.as_ref().map(|u| read(sys.udc_class.join(u).join("state"))).filter(|s| !s.is_empty()).unwrap_or_else(|| if udc.is_some() { "unknown".into() } else { "none".into() });
    let mounted = mounted(sys);
    let mounted_secs = read(sys.mounted_at()).parse::<f64>().ok().map(|t| (uptime() - t).max(0.0));
    Status {
        udc,
        udc_state,
        host_switch: !host_devices(sys).is_empty(),
        mounted_secs: mounted.as_ref().and(mounted_secs),
        mounted,
        auto_minutes: read(sys.auto_minutes()).parse().unwrap_or(0),
        timer_off: sys.timer_off().exists(),
    }
}

/// Seconds until the automatic unmount, or None when it is off for this mount.
pub fn auto_unmount_in(s: &Status) -> Option<u64> {
    if s.auto_minutes == 0 || s.timer_off || s.mounted.is_none() {
        return None;
    }
    Some((s.auto_minutes as f64 * 60.0 - s.mounted_secs?).max(0.0) as u64)
}

// ---- root side -------------------------------------------------------------------------------------------

fn systemctl(sys: &Sys, args: &[&str]) -> bool {
    sys.real && Command::new("systemctl").args(args).output().map(|o| o.status.success()).unwrap_or(false)
}

fn pause_others(sys: &Sys, udc: &str) {
    let mut paused = Vec::new();
    for unit in VENDOR_UNITS {
        if systemctl(sys, &["is-active", "--quiet", unit]) {
            systemctl(sys, &["stop", unit]);
            paused.push(format!("unit {unit}"));
        }
    }
    if let Ok(rd) = fs::read_dir(sys.gadgets()) {
        for g in rd.flatten() {
            if g.path() != sys.gadget() && read(g.path().join("UDC")) == udc && write(g.path().join("UDC"), "").is_ok() {
                paused.push(format!("gadget {}", g.file_name().to_string_lossy()));
            }
        }
    }
    if !paused.is_empty() {
        let _ = fs::write(sys.paused(), paused.join("\n") + "\n");
    }
}

fn resume_others(sys: &Sys) {
    let text = read(sys.paused());
    if text.is_empty() {
        return;
    }
    let udc = find_udc(sys);
    for line in text.lines().rev() {
        match line.split_once(' ') {
            Some(("unit", name)) => {
                systemctl(sys, &["start", name]);
            }
            Some(("gadget", name)) => {
                if let Some(u) = &udc {
                    let _ = write(sys.gadgets().join(name).join("UDC"), u);
                }
            }
            _ => {}
        }
    }
    let _ = fs::remove_file(sys.paused());
}

fn teardown(sys: &Sys) -> Result<(), GadgetError> {
    let g = sys.gadget();
    if g.is_dir() {
        let _ = write(g.join("UDC"), "");
        if sys.real {
            let _ = fs::remove_file(sys.config().join("mass_storage.usb0"));
            let mut dirs: Vec<PathBuf> = vec![sys.config().join("strings/0x409"), sys.config()];
            if let Ok(rd) = fs::read_dir(sys.function()) {
                dirs.extend(rd.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("lun.") && n != "lun.0")));
            }
            dirs.extend([sys.function(), g.join("strings/0x409"), g.clone()]);
            for d in dirs {
                let _ = fs::remove_dir(d);
            }
        } else {
            let _ = fs::remove_dir_all(&g); // plain directories stand in for configfs in tests
        }
        if g.is_dir() {
            return Err(err("could not remove the USB gadget"));
        }
    }
    for f in [sys.mounted_at(), sys.timer_off(), sys.presented(), sys.auto_minutes()] {
        let _ = fs::remove_file(f);
    }
    resume_others(sys);
    Ok(())
}

pub struct MountRequest {
    pub image: Option<(PathBuf, Mode, bool)>,
    pub files_drive: Option<PathBuf>,
    pub auto_minutes: u32,
}

/// Presents an image (as "disk" or "cdrom"), the files drive, or both. The image is always the first unit, which
/// is the one firmware boots from.
pub fn mount(sys: &Sys, req: &MountRequest) -> Result<(), GadgetError> {
    let mut units: Vec<(PathBuf, bool, bool, bool)> = Vec::new(); // file, cdrom, read-only, files drive
    if let Some((path, mode, writable)) = &req.image {
        units.push((path.clone(), *mode == Mode::Cdrom, !writable || *mode == Mode::Cdrom, false));
    }
    if let Some(p) = &req.files_drive {
        units.push((p.clone(), false, false, true));
    }
    if sys.gadget().is_dir() {
        return Err(err("something is already mounted"));
    }
    if units.is_empty() {
        return Err(err("nothing to mount"));
    }
    for (file, ..) in &units {
        if !file.is_file() {
            return Err(err(format!("no such image: {}", file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())));
        }
    }
    if sys.real {
        let _ = Command::new("modprobe").arg("libcomposite").output();
        if !sys.gadgets().is_dir() {
            let _ = Command::new("mount").args(["-t", "configfs", "none"]).arg(&sys.configfs).output();
        }
    }
    if !sys.gadgets().is_dir() {
        return Err(err("kernel has no USB gadget support"));
    }
    let udc = find_udc(sys).ok_or_else(|| err("no USB device controller (is dtoverlay=dwc2 set?)"))?;
    fs::create_dir_all(&sys.run).map_err(err)?;
    let serial: String = read("/etc/machine-id").chars().take(16).collect();
    let serial = if serial.is_empty() { "0000000000000001".to_string() } else { serial };

    let build = || -> std::io::Result<()> {
        let g = sys.gadget();
        let s = |p: PathBuf| -> PathBuf { p };
        fs::create_dir(&g)?;
        write(g.join("idVendor"), "0x1d6b")?; // Linux Foundation
        write(g.join("idProduct"), "0x0104")?; // Multifunction Composite Gadget
        write(g.join("bcdUSB"), "0x0200")?;
        fs::create_dir_all(g.join("strings/0x409"))?;
        write(s(g.join("strings/0x409/serialnumber")), &serial)?;
        write(g.join("strings/0x409/manufacturer"), "ZeroMount")?;
        write(g.join("strings/0x409/product"), "Virtual Drive")?;
        fs::create_dir_all(sys.config().join("strings/0x409"))?;
        write(sys.config().join("strings/0x409/configuration"), "Mass Storage")?;
        write(sys.config().join("MaxPower"), "250")?;
        fs::create_dir_all(sys.function())?;
        write(sys.function().join("stall"), "0")?;
        for (n, (file, cdrom, ro, _)) in units.iter().enumerate() {
            let lun = sys.function().join(format!("lun.{n}"));
            if !lun.is_dir() {
                fs::create_dir(&lun)?; // lun.0 comes with the function
            }
            write(lun.join("removable"), "1")?;
            write(lun.join("cdrom"), u8::from(*cdrom))?;
            write(lun.join("ro"), u8::from(*ro))?;
            write(lun.join("file"), file.display())?;
        }
        std::os::unix::fs::symlink(sys.function(), sys.config().join("mass_storage.usb0"))?;
        pause_others(sys, &udc);
        write(g.join("UDC"), &udc)?;
        let _ = fs::remove_file(sys.timer_off());
        let list: Vec<Value> = units.iter().map(|(f, _, _, files)| json!({"path": f.display().to_string(), "files": files})).collect();
        fs::write(sys.presented(), Value::Array(list).to_string())?;
        fs::write(sys.mounted_at(), uptime().to_string())?;
        fs::write(sys.auto_minutes(), req.auto_minutes.to_string())
    };
    if let Err(e) = build() {
        let _ = teardown(sys);
        return Err(err(format!("could not mount: {}", e.to_string().split(" (os").next().unwrap_or(""))));
    }
    Ok(())
}

pub fn unmount(sys: &Sys) -> Result<(), GadgetError> {
    teardown(sys)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake /sys and /run with a controller and a free configfs.
    fn fake() -> (tempfile::TempDir, Sys) {
        let t = tempfile::tempdir().unwrap();
        let sys = Sys {
            configfs: t.path().join("config"),
            udc_class: t.path().join("udc"),
            usb_devices: t.path().join("usb"),
            run: t.path().join("run"),
            real: false,
        };
        fs::create_dir_all(sys.gadgets()).unwrap();
        fs::create_dir_all(sys.udc_class.join("fe980000.usb")).unwrap();
        fs::write(sys.udc_class.join("fe980000.usb/state"), "configured\n").unwrap();
        fs::create_dir_all(&sys.usb_devices).unwrap();
        (t, sys)
    }

    fn image(t: &tempfile::TempDir, name: &str) -> PathBuf {
        let p = t.path().join(name);
        fs::write(&p, vec![0u8; 2048]).unwrap();
        p
    }

    #[test]
    fn nothing_mounted_at_first() {
        let (_t, sys) = fake();
        let s = status(&sys);
        assert_eq!(s.udc.as_deref(), Some("fe980000.usb"));
        assert_eq!(s.udc_state, "configured");
        assert!(!s.host_switch && s.mounted.is_none());
        assert_eq!(auto_unmount_in(&s), None);
    }

    #[test]
    fn mount_writes_the_gadget_and_status_reads_it_back() {
        let (t, sys) = fake();
        let img = image(&t, "a.iso");
        let drive = image(&t, "files.img");
        mount(&sys, &MountRequest { image: Some((img.clone(), Mode::Disk, true)), files_drive: Some(drive.clone()), auto_minutes: 30 }).unwrap();
        let g = sys.gadget();
        assert_eq!(read(g.join("UDC")), "fe980000.usb");
        assert_eq!(read(g.join("idVendor")), "0x1d6b");
        let f = sys.function();
        assert_eq!(read(f.join("lun.0/file")), img.display().to_string());
        assert_eq!(read(f.join("lun.0/ro")), "0");
        assert_eq!(read(f.join("lun.1/file")), drive.display().to_string());
        assert!(sys.config().join("mass_storage.usb0").exists());
        let s = status(&sys);
        let m = s.mounted.unwrap();
        assert_eq!((m.path.as_str(), m.mode, m.writable, m.files_drive, m.ejected), (img.to_str().unwrap(), Mode::Disk, true, true, false));
        assert_eq!(s.auto_minutes, 30);
        assert!(auto_unmount_in(&status(&sys)).unwrap() <= 1800);
    }

    #[test]
    fn cdrom_is_always_read_only_and_shows_as_cdrom() {
        let (t, sys) = fake();
        mount(&sys, &MountRequest { image: Some((image(&t, "a.iso"), Mode::Cdrom, true)), files_drive: None, auto_minutes: 0 }).unwrap();
        assert_eq!(read(sys.function().join("lun.0/ro")), "1");
        let m = status(&sys).mounted.unwrap();
        assert_eq!((m.mode, m.writable, m.files_drive), (Mode::Cdrom, false, false));
    }

    #[test]
    fn eject_by_the_computer_is_noticed() {
        let (t, sys) = fake();
        mount(&sys, &MountRequest { image: Some((image(&t, "a.iso"), Mode::Disk, false)), files_drive: None, auto_minutes: 0 }).unwrap();
        fs::write(sys.function().join("lun.0/file"), "\n").unwrap(); // the kernel forgets the file on eject
        let m = status(&sys).mounted.unwrap();
        assert!(m.ejected);
        assert!(m.path.ends_with("a.iso")); // still known from the record
    }

    #[test]
    fn unmount_cleans_up_and_allows_a_new_mount() {
        let (t, sys) = fake();
        let req = || MountRequest { image: Some((image(&t, "a.iso"), Mode::Disk, false)), files_drive: None, auto_minutes: 5 };
        mount(&sys, &req()).unwrap();
        assert_eq!(mount(&sys, &req()), Err(err("something is already mounted")));
        unmount(&sys).unwrap();
        assert!(!sys.gadget().exists() && !sys.presented().exists() && !sys.mounted_at().exists());
        assert!(status(&sys).mounted.is_none());
        mount(&sys, &req()).unwrap();
    }

    #[test]
    fn refusals() {
        let (t, sys) = fake();
        let none = MountRequest { image: None, files_drive: None, auto_minutes: 0 };
        assert_eq!(mount(&sys, &none), Err(err("nothing to mount")));
        let missing = MountRequest { image: Some((t.path().join("nope.iso"), Mode::Disk, false)), files_drive: None, auto_minutes: 0 };
        assert!(mount(&sys, &missing).unwrap_err().0.starts_with("no such image"));
        fs::remove_dir_all(sys.udc_class.join("fe980000.usb")).unwrap();
        let req = MountRequest { image: Some((image(&t, "a.iso"), Mode::Disk, false)), files_drive: None, auto_minutes: 0 };
        assert!(mount(&sys, &req).unwrap_err().0.contains("USB device controller"));
        assert!(!sys.gadget().exists());
    }

    #[test]
    fn host_switch_is_seen_from_devices_on_the_bus() {
        let (_t, sys) = fake();
        let dev = sys.usb_devices.join("1-1");
        fs::create_dir_all(&dev).unwrap();
        fs::write(dev.join("idVendor"), "0951\n").unwrap();
        fs::write(dev.join("idProduct"), "1666\n").unwrap();
        fs::create_dir_all(sys.usb_devices.join("usb1")).unwrap(); // root hubs are ignored
        assert_eq!(host_devices(&sys), ["0951:1666"]);
        assert!(status(&sys).host_switch);
    }

    #[test]
    fn auto_unmount_countdown_rules() {
        let base = Status { udc: None, udc_state: String::new(), host_switch: false, mounted: Some(Mounted { path: "x".into(), mode: Mode::Disk, writable: false, files_drive: false, ejected: false }), mounted_secs: Some(600.0), auto_minutes: 60, timer_off: false };
        assert_eq!(auto_unmount_in(&base), Some(3000));
        assert_eq!(auto_unmount_in(&Status { timer_off: true, ..base.clone() }), None);
        assert_eq!(auto_unmount_in(&Status { auto_minutes: 0, ..base.clone() }), None);
        assert_eq!(auto_unmount_in(&Status { mounted_secs: Some(99999.0), ..base }), Some(0));
    }
}
