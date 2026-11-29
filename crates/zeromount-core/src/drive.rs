// SPDX-License-Identifier: MIT
//! The files drive: a FAT32 or exFAT volume kept in one file, presented over USB next to an image (or alone) so
//! drivers and installers can travel with it. A filesystem must only be used from one side at a time: while the
//! drive is not presented it is attached at the shared folder; it is detached before a computer gets it.

use crate::config::DriveFormat;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;

pub const LABEL: &str = "ZEROMOUNT";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriveInfo {
    pub format: DriveFormat,
    pub size_mb: u64,
}

/// The existing drive's format and size, or None if it has not been created.
pub fn info(file: &Path) -> Option<DriveInfo> {
    let mut boot = [0u8; 512];
    std::fs::File::open(file).ok()?.read_exact(&mut boot).ok()?;
    let size = std::fs::metadata(file).ok()?.len();
    let format = if &boot[3..11] == b"EXFAT   " { DriveFormat::Exfat } else { DriveFormat::Fat32 };
    Some(DriveInfo { format, size_mb: size / (1024 * 1024) })
}

/// True when something is mounted on `dir` (its device differs from its parent's).
pub fn is_attached(dir: &Path) -> bool {
    let (Ok(a), Some(Ok(b))) = (std::fs::metadata(dir), dir.parent().map(std::fs::metadata)) else { return false };
    a.dev() != b.dev()
}

fn mkfs_command(format: DriveFormat) -> Vec<&'static str> {
    match format {
        DriveFormat::Fat32 => vec!["mkfs.vfat", "-F", "32", "-n", LABEL],
        DriveFormat::Exfat => vec!["mkfs.exfat", "-L", LABEL],
    }
}

/// Creates the drive, replacing any existing one. Sparse: space is only used as files are added.
/// The message when the tool that formats the files drive is missing, with the package that has it.
pub fn not_installed(tool: &str) -> String {
    let package = if tool == "mkfs.exfat" { "exfatprogs" } else { "dosfstools" };
    format!("{tool} is not installed (sudo apt install {package})")
}

pub fn create(file: &Path, format: DriveFormat, size_mb: u32) -> Result<DriveInfo, String> {
    let size = size_mb as u64 * 1024 * 1024;
    let existing = std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
    let dir = file.parent().ok_or("no folder")?;
    let free = crate::download::free_bytes(dir).unwrap_or(0);
    if free + existing < size + 64 * 1024 * 1024 {
        return Err("not enough free space for the files drive".into());
    }
    let tmp = file.with_extension("new");
    let result = (|| {
        let f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        f.set_len(size).map_err(|e| e.to_string())?;
        drop(f);
        let cmd = mkfs_command(format);
        let out = Command::new(cmd[0])
            .args(&cmd[1..])
            .arg(&tmp)
            .output()
            .map_err(|_| not_installed(cmd[0]))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("could not format the files drive: {}", err.trim().chars().take(100).collect::<String>()));
        }
        std::fs::rename(&tmp, file).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result?;
    info(file).ok_or_else(|| "the files drive was not created".into())
}

/// Makes the drive's contents available at `shared`, owned by the user.
pub fn attach(file: &Path, shared: &Path, uid: u32, gid: u32) -> Result<(), String> {
    if !file.exists() || is_attached(shared) {
        return Ok(());
    }
    std::fs::create_dir_all(shared).map_err(|e| e.to_string())?;
    // Unattached, the folder is read-only so nothing is saved where it would be hidden once the drive is attached.
    let _ = std::fs::set_permissions(shared, std::os::unix::fs::PermissionsExt::from_mode(0o555));
    let opts = format!("loop,uid={uid},gid={gid},umask=022,noatime");
    let out = Command::new("mount").args(["-o", &opts]).arg(file).arg(shared).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("could not open the files drive: {}", String::from_utf8_lossy(&out.stderr).trim().chars().take(100).collect::<String>()))
    }
}

/// Flushes and releases the drive so it can be presented over USB or replaced.
pub fn detach(shared: &Path) -> Result<(), String> {
    if !is_attached(shared) {
        return Ok(());
    }
    let out = Command::new("umount").arg(shared).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err("the shared folder is in use on this device; close its files first".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_reads_format_and_size() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("d.img");
        assert!(info(&p).is_none());
        let mut boot = vec![0u8; 512];
        boot[3..11].copy_from_slice(b"EXFAT   ");
        let mut data = boot.clone();
        data.resize(3 * 1024 * 1024, 0);
        std::fs::write(&p, &data).unwrap();
        assert_eq!(info(&p), Some(DriveInfo { format: DriveFormat::Exfat, size_mb: 3 }));
        data[3..11].copy_from_slice(b"MSDOS5.0");
        std::fs::write(&p, &data).unwrap();
        assert_eq!(info(&p).unwrap().format, DriveFormat::Fat32);
    }

    #[test]
    fn a_plain_folder_is_not_attached() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("shared")).unwrap();
        assert!(!is_attached(&t.path().join("shared")));
        assert!(!is_attached(&t.path().join("missing")));
    }

    #[test]
    fn a_missing_formatter_names_the_package_to_install() {
        assert_eq!(not_installed("mkfs.exfat"), "mkfs.exfat is not installed (sudo apt install exfatprogs)");
        assert_eq!(not_installed("mkfs.vfat"), "mkfs.vfat is not installed (sudo apt install dosfstools)");
    }

    #[test]
    fn exfat_is_created_too_when_its_tool_exists() {
        if Command::new("mkfs.exfat").arg("-V").output().is_err() {
            return; // exfatprogs is not installed on this machine
        }
        let t = tempfile::tempdir().unwrap();
        let i = create(&t.path().join("d.img"), DriveFormat::Exfat, 64).unwrap();
        assert_eq!(i, DriveInfo { format: DriveFormat::Exfat, size_mb: 64 });
    }

    #[test]
    fn create_makes_a_formatted_sparse_file_when_mkfs_exists() {
        if Command::new("mkfs.vfat").arg("--help").output().is_err() {
            return; // dosfstools not installed on this machine
        }
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("d.img");
        let i = create(&p, DriveFormat::Fat32, 64).unwrap();
        assert_eq!(i, DriveInfo { format: DriveFormat::Fat32, size_mb: 64 });
    }
}
