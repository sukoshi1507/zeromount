// SPDX-License-Identifier: MIT
//! The local image library: files in `~/zeromount/images` that can be mounted.

use std::path::{Path, PathBuf};

pub const IMAGE_EXTENSIONS: [&str; 9] = ["iso", "img", "raw", "dd", "bin", "ima", "dsk", "hdd", "usb"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Disk,
    Cdrom,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Disk => "disk",
            Mode::Cdrom => "cdrom",
        }
    }
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "disk" => Some(Mode::Disk),
            "cdrom" => Some(Mode::Cdrom),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// Path relative to the images folder.
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    pub mode: Mode,
}

pub fn has_image_extension(name: &str) -> bool {
    Path::new(name).extension().and_then(|e| e.to_str()).is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// True if the file starts with an MBR/GPT boot sector (bytes 510-511 are 55 AA).
pub fn has_boot_signature(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let mut sig = [0u8; 2];
    f.seek(SeekFrom::Start(510)).is_ok() && f.read_exact(&mut sig).is_ok() && sig == [0x55, 0xAA]
}

/// Hybrid ISOs and raw disk images boot as a plain USB disk; an ISO without a boot sector only makes sense
/// as an optical drive.
pub fn default_mode(path: &Path) -> Mode {
    let iso = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("iso"));
    if iso && !has_boot_signature(path) {
        Mode::Cdrom
    } else {
        Mode::Disk
    }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() && depth < 4 => walk(&p, out, depth + 1),
            Ok(t) if t.is_file() => out.push(p),
            _ => {}
        }
    }
}

pub fn list(dir: &Path) -> Vec<Image> {
    let mut files = Vec::new();
    walk(dir, &mut files, 0);
    let mut images: Vec<Image> = files
        .into_iter()
        .filter_map(|p| {
            let name = p.strip_prefix(dir).ok()?.to_string_lossy().into_owned();
            if !has_image_extension(&name) {
                return None;
            }
            let size = std::fs::metadata(&p).ok()?.len();
            Some(Image { mode: default_mode(&p), name, path: p, size })
        })
        .collect();
    images.sort_by_key(|i| i.name.to_lowercase());
    images
}

/// Maps a library-relative name to a path, refusing anything that resolves outside the folder.
pub fn resolve(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let root = dir.canonicalize().map_err(|_| "no images folder".to_string())?;
    let path = root.join(name).canonicalize().map_err(|_| format!("no such image: {name}"))?;
    if !path.starts_with(&root) || !path.is_file() {
        return Err(format!("no such image: {name}"));
    }
    Ok(path)
}

pub fn human_size(n: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else if v >= 100.0 {
        format!("{v:.0} {}", UNITS[u])
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_images_sorted_and_picks_a_mode() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::write(d.join("b.iso"), vec![0u8; 1024]).unwrap();
        let mut boot = vec![0u8; 1024];
        boot[510] = 0x55;
        boot[511] = 0xAA;
        std::fs::write(d.join("A.ISO"), boot).unwrap();
        std::fs::write(d.join("notes.txt"), "x").unwrap();
        std::fs::create_dir(d.join("sub")).unwrap();
        std::fs::write(d.join("sub/disk.img"), vec![0u8; 600]).unwrap();
        let l = list(d);
        let names: Vec<_> = l.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["A.ISO", "b.iso", "sub/disk.img"]);
        assert_eq!(l[0].mode, Mode::Disk); // hybrid ISO
        assert_eq!(l[1].mode, Mode::Cdrom); // plain ISO
        assert_eq!(l[2].mode, Mode::Disk);
    }

    #[test]
    fn resolve_refuses_escapes() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("images");
        std::fs::create_dir(&d).unwrap();
        std::fs::write(d.join("ok.img"), "x").unwrap();
        std::fs::write(t.path().join("secret.img"), "x").unwrap();
        assert!(resolve(&d, "ok.img").is_ok());
        assert!(resolve(&d, "../secret.img").is_err());
        assert!(resolve(&d, "missing.img").is_err());
        std::os::unix::fs::symlink(t.path().join("secret.img"), d.join("link.img")).unwrap();
        assert!(resolve(&d, "link.img").is_err());
    }

    #[test]
    fn sizes() {
        assert_eq!(human_size(999), "999 B");
        assert_eq!(human_size(6_540_910_592), "6.5 GB");
        assert_eq!(human_size(25_653_247), "25.7 MB");
    }
}
