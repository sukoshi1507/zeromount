// SPDX-License-Identifier: MIT
//! Where things live. The user's data is in `~/zeromount`; the kernel interfaces are under /sys and /run.

use std::path::{Path, PathBuf};

/// The root helper, installed with the package (files under /usr/lib must start with the package name).
pub const HELPER: &str = "/usr/lib/zeromount-cardputer/zeromount-helper";

/// The user's folder: images, the files drive, settings and caches. Owned by the user, never by root.
#[derive(Clone, Debug)]
pub struct UserDirs {
    pub root: PathBuf,
}

impl UserDirs {
    pub fn new(home: &Path) -> Self {
        Self { root: home.join("zeromount") }
    }
    pub fn images(&self) -> PathBuf {
        self.root.join("images")
    }
    /// Where the files drive's contents appear while it is not presented over USB.
    pub fn shared(&self) -> PathBuf {
        self.root.join("shared")
    }
    pub fn files_drive(&self) -> PathBuf {
        self.root.join("files-drive.img")
    }
    pub fn config(&self) -> PathBuf {
        self.root.join("config.json")
    }
    pub fn verified(&self) -> PathBuf {
        self.root.join("cache").join("verified.json")
    }
    pub fn ensure(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(self.images())?;
        std::fs::create_dir_all(self.root.join("cache"))
    }
}

/// Kernel and runtime locations, replaceable in tests.
#[derive(Clone, Debug)]
pub struct Sys {
    pub configfs: PathBuf,
    pub udc_class: PathBuf,
    pub usb_devices: PathBuf,
    pub run: PathBuf,
    /// False in tests: no modprobe, mount or systemctl, and plain directories stand in for configfs.
    pub real: bool,
}

impl Default for Sys {
    fn default() -> Self {
        Self {
            configfs: "/sys/kernel/config".into(),
            udc_class: "/sys/class/udc".into(),
            usb_devices: "/sys/bus/usb/devices".into(),
            run: "/run/zeromount".into(),
            real: true,
        }
    }
}

impl Sys {
    pub fn gadgets(&self) -> PathBuf {
        self.configfs.join("usb_gadget")
    }
    pub fn gadget(&self) -> PathBuf {
        self.gadgets().join("zeromount")
    }
    pub fn function(&self) -> PathBuf {
        self.gadget().join("functions/mass_storage.usb0")
    }
    pub fn config(&self) -> PathBuf {
        self.gadget().join("configs/c.1")
    }
    pub fn paused(&self) -> PathBuf {
        self.run.join("paused-gadgets")
    }
    pub fn mounted_at(&self) -> PathBuf {
        self.run.join("mounted-at")
    }
    pub fn presented(&self) -> PathBuf {
        self.run.join("presented")
    }
    pub fn timer_off(&self) -> PathBuf {
        self.run.join("timer-off")
    }
    pub fn auto_minutes(&self) -> PathBuf {
        self.run.join("auto-minutes")
    }
}
