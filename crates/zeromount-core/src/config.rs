// SPDX-License-Identifier: MIT
//! The user's settings, kept in `~/zeromount/config.json`.

use crate::paths::UserDirs;
use serde::{Deserialize, Serialize};

pub const AUTO_UNMOUNT_CHOICES: [u32; 6] = [0, 30, 60, 120, 240, 480];
pub const DRIVE_SIZE_CHOICES: [u32; 5] = [256, 1024, 2048, 4096, 8192];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DriveFormat {
    Fat32,
    Exfat,
}

impl DriveFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            DriveFormat::Fat32 => "fat32",
            DriveFormat::Exfat => "exfat",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            DriveFormat::Fat32 => "FAT32",
            DriveFormat::Exfat => "exFAT",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "fat32" => Some(DriveFormat::Fat32),
            "exfat" => Some(DriveFormat::Exfat),
            _ => None,
        }
    }
    pub fn next(self) -> Self {
        match self {
            DriveFormat::Fat32 => DriveFormat::Exfat,
            DriveFormat::Exfat => DriveFormat::Fat32,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Unmount this many minutes after mounting; 0 disables.
    pub auto_unmount_minutes: u32,
    pub default_writable: bool,
    /// Image mounted when the app opens with nothing mounted; empty for none.
    pub default_image: String,
    pub files_drive: bool,
    /// Chiptune on the Downloads page.
    pub music: bool,
    pub files_drive_format: DriveFormat,
    pub files_drive_size_mb: u32,
    /// "fr" or "en"; empty follows $LANG.
    pub language: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_unmount_minutes: 60,
            default_writable: false,
            default_image: String::new(),
            files_drive: false,
            music: true,
            files_drive_format: DriveFormat::Fat32,
            files_drive_size_mb: 1024,
            language: String::new(),
        }
    }
}

impl Settings {
    /// Missing or broken file: the defaults. Values out of range are put back.
    pub fn load(dirs: &UserDirs) -> Self {
        let mut s: Settings =
            std::fs::read_to_string(dirs.config()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        if !AUTO_UNMOUNT_CHOICES.contains(&s.auto_unmount_minutes) {
            s.auto_unmount_minutes = 60;
        }
        if !DRIVE_SIZE_CHOICES.contains(&s.files_drive_size_mb) {
            s.files_drive_size_mb = 1024;
        }
        s
    }

    pub fn save(&self, dirs: &UserDirs) -> std::io::Result<()> {
        std::fs::create_dir_all(&dirs.root)?;
        let tmp = dirs.config().with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).unwrap_or_default() + "\n")?;
        std::fs::rename(tmp, dirs.config())
    }
}

/// The value after `current` in a list of choices, wrapping around.
pub fn cycle<T: Copy + PartialEq>(choices: &[T], current: T) -> T {
    let i = choices.iter().position(|c| *c == current).map_or(0, |i| i + 1);
    choices[i % choices.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_repair() {
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(t.path());
        assert_eq!(Settings::load(&dirs), Settings::default());
        let s = Settings { auto_unmount_minutes: 120, files_drive: true, files_drive_format: DriveFormat::Exfat, ..Default::default() };
        s.save(&dirs).unwrap();
        assert_eq!(Settings::load(&dirs), s);
        std::fs::write(dirs.config(), r#"{"auto_unmount_minutes": 7, "files_drive_size_mb": 3}"#).unwrap();
        let r = Settings::load(&dirs);
        assert_eq!((r.auto_unmount_minutes, r.files_drive_size_mb), (60, 1024));
        std::fs::write(dirs.config(), "not json").unwrap();
        assert_eq!(Settings::load(&dirs), Settings::default());
    }

    #[test]
    fn cycling_wraps() {
        assert_eq!(cycle(&AUTO_UNMOUNT_CHOICES, 0), 30);
        assert_eq!(cycle(&AUTO_UNMOUNT_CHOICES, 480), 0);
        assert_eq!(cycle(&AUTO_UNMOUNT_CHOICES, 5), 0);
    }
}
