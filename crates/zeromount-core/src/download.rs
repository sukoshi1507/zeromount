// SPDX-License-Identifier: MIT
//! Background image downloads: resume, SHA-256 check, unpacking. One download at a time (Wi-Fi and the SD card
//! gain nothing from more). The checksum is of the file as published, so it is checked before unpacking.

use crate::catalog::{Entry, EntryMode, USER_AGENT};
use crate::paths::UserDirs;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const RETRIES: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// In the download list, waiting for the user to start the list.
    Listed,
    Queued,
    Downloading,
    Verifying,
    Unpacking,
    Done,
    Error,
}

impl State {
    pub fn active(self) -> bool {
        matches!(self, State::Queued | State::Downloading | State::Verifying | State::Unpacking)
    }
}

#[derive(Clone, Debug)]
pub struct Info {
    pub id: String,
    pub name: String,
    pub state: State,
    pub received: u64,
    pub total: u64,
    pub speed: u64,
    pub error: String,
}

struct Job {
    entry: Entry,
    state: Mutex<(State, String)>,
    received: AtomicU64,
    speed: AtomicU64,
    cancel: AtomicBool,
}

impl Job {
    fn set(&self, s: State) {
        self.state.lock().unwrap().0 = s;
    }
    fn fail(&self, msg: String) {
        *self.state.lock().unwrap() = (State::Error, msg);
    }
    fn info(&self) -> Info {
        let (state, error) = self.state.lock().unwrap().clone();
        Info {
            id: self.entry.id.clone(),
            name: self.entry.name.clone(),
            state,
            received: self.received.load(Ordering::Relaxed),
            total: self.entry.size,
            speed: self.speed.load(Ordering::Relaxed),
            error,
        }
    }
}

struct Shared {
    jobs: Mutex<Vec<Arc<Job>>>,
    wake: Condvar,
    /// Set when the app quits: running downloads stop but keep their partial file, to resume next time.
    quitting: AtomicBool,
}

#[derive(Clone)]
pub struct Downloads {
    shared: Arc<Shared>,
    dirs: UserDirs,
}

#[derive(Debug)]
struct Cancelled;

enum Failure {
    Cancelled,
    Message(String),
}

impl From<Cancelled> for Failure {
    fn from(_: Cancelled) -> Self {
        Failure::Cancelled
    }
}

fn msg<T: ToString>(e: T) -> Failure {
    Failure::Message(e.to_string())
}

pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid C string and `st` a properly sized out parameter.
    (unsafe { libc::statvfs(c.as_ptr(), &mut st) } == 0).then(|| st.f_bavail as u64 * st.f_frsize as u64)
}

impl Downloads {
    pub fn new(dirs: UserDirs) -> Self {
        let shared = Arc::new(Shared { jobs: Mutex::new(Vec::new()), wake: Condvar::new(), quitting: AtomicBool::new(false) });
        let d = Self { shared, dirs };
        let worker = d.clone();
        std::thread::spawn(move || worker.run());
        d
    }

    pub fn list(&self) -> Vec<Info> {
        self.shared.jobs.lock().unwrap().iter().map(|j| j.info()).collect()
    }

    pub fn any_active(&self) -> bool {
        self.list().iter().any(|i| i.state.active())
    }

    /// Starts a download now (it waits its turn if another one is running).
    pub fn start(&self, entry: &Entry) -> Result<(), String> {
        self.enqueue(entry, State::Queued)
    }

    /// Puts an entry in the download list; nothing downloads until `start_list`.
    pub fn add_to_list(&self, entry: &Entry) -> Result<(), String> {
        self.enqueue(entry, State::Listed)
    }

    /// Starts everything in the list, in the order it was added. Returns how many were waiting.
    pub fn start_list(&self) -> usize {
        let jobs = self.shared.jobs.lock().unwrap();
        let mut n = 0;
        for j in jobs.iter().filter(|j| j.info().state == State::Listed) {
            j.set(State::Queued);
            n += 1;
        }
        self.shared.wake.notify_one();
        n
    }

    fn enqueue(&self, entry: &Entry, initial: State) -> Result<(), String> {
        self.dirs.ensure().map_err(|e| e.to_string())?;
        let free = free_bytes(&self.dirs.images()).unwrap_or(u64::MAX);
        if free < entry.space_needed() + 64 * 1024 * 1024 {
            return Err("not enough free space".into());
        }
        let mut jobs = self.shared.jobs.lock().unwrap();
        if let Some(j) = jobs.iter().find(|j| j.entry.id == entry.id && (j.info().state.active() || j.info().state == State::Listed)) {
            if initial == State::Queued && j.info().state == State::Listed {
                j.set(State::Queued); // "download now" on something already in the list
                self.shared.wake.notify_one();
            }
            return Ok(());
        }
        jobs.retain(|j| j.entry.id != entry.id);
        jobs.push(Arc::new(Job {
            entry: entry.clone(),
            state: Mutex::new((initial, String::new())),
            received: AtomicU64::new(0),
            speed: AtomicU64::new(0),
            cancel: AtomicBool::new(false),
        }));
        self.shared.wake.notify_one();
        Ok(())
    }

    pub fn cancel(&self, id: &str) {
        let mut jobs = self.shared.jobs.lock().unwrap();
        if let Some(j) = jobs.iter().find(|j| j.entry.id == id) {
            j.cancel.store(true, Ordering::Relaxed);
            if j.info().state == State::Queued {
                jobs.retain(|j| j.entry.id != id);
            }
        }
    }

    pub fn dismiss(&self, id: &str) {
        self.shared.jobs.lock().unwrap().retain(|j| !(j.entry.id == id && !j.info().state.active()));
    }

    /// Stops every download and waits for the curl processes to end, keeping the partial files so they resume
    /// (`curl -C -`) the next time. Call it before the app exits: curl would otherwise outlive it.
    pub fn shutdown(&self) {
        self.shared.quitting.store(true, Ordering::Relaxed);
        for j in self.shared.jobs.lock().unwrap().iter() {
            j.cancel.store(true, Ordering::Relaxed);
        }
        for _ in 0..40 {
            if !self.any_active() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn next(&self) -> Arc<Job> {
        let mut jobs = self.shared.jobs.lock().unwrap();
        loop {
            if self.shared.quitting.load(Ordering::Relaxed) {
                jobs = self.shared.wake.wait_timeout(jobs, Duration::from_secs(3600)).unwrap().0;
                continue;
            }
            if let Some(j) = jobs.iter().find(|j| j.info().state == State::Queued) {
                return j.clone();
            }
            jobs = self.shared.wake.wait(jobs).unwrap();
        }
    }

    fn run(&self) {
        loop {
            let job = self.next();
            let part = self.dirs.images().join(format!("{}.part", job.entry.filename));
            match self.process(&job, &part) {
                Ok(()) => job.set(State::Done),
                Err(Failure::Cancelled) => {
                    if !self.shared.quitting.load(Ordering::Relaxed) {
                        let _ = fs::remove_file(&part); // cancelled by the user: nothing to resume
                    }
                    self.shared.jobs.lock().unwrap().retain(|j| !Arc::ptr_eq(j, &job));
                }
                Err(Failure::Message(m)) => {
                    if m.contains("checksum") || m.contains("larger") {
                        let _ = fs::remove_file(&part);
                    }
                    job.fail(m);
                }
            }
        }
    }

    fn process(&self, job: &Job, part: &Path) -> Result<(), Failure> {
        let entry = &job.entry;
        let have = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
        if free_bytes(&self.dirs.images()).is_some_and(|f| f + have < entry.space_needed() + 64 * 1024 * 1024) {
            return Err(Failure::Message("not enough free space".into()));
        }
        fetch(job, part)?;
        job.set(State::Verifying);
        let digest = sha256_file(part, &job.cancel)?;
        if digest != entry.sha256 {
            return Err(Failure::Message("checksum mismatch; download discarded".into()));
        }
        let final_path = self.dirs.images().join(entry.final_filename());
        if let Some(kind) = &entry.compression {
            job.set(State::Unpacking);
            let tmp = final_path.with_extension("unpack");
            let r = unpack(kind, part, &tmp, &job.cancel);
            if r.is_err() {
                let _ = fs::remove_file(&tmp);
            }
            r?;
            fs::rename(&tmp, &final_path).map_err(msg)?;
            let _ = fs::remove_file(part);
        } else {
            fs::rename(part, &final_path).map_err(msg)?;
        }
        record_verified(&self.dirs, &final_path, &entry.sha256);
        if entry.mode == EntryMode::File {
            // Files meant for the computer go into the files drive's shared folder when it is attached.
            let shared = self.dirs.shared();
            if crate::drive::is_attached(&shared) {
                let _ = fs::copy(&final_path, shared.join(entry.final_filename()));
            }
        }
        Ok(())
    }
}

fn sha256_file(path: &Path, cancel: &AtomicBool) -> Result<String, Failure> {
    let mut f = File::open(path).map_err(msg)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Failure::Cancelled);
        }
        let n = f.read(&mut buf).map_err(msg)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Downloads with curl (on the image; it also resolves names, which a static Rust build cannot do reliably on
/// another glibc). `-C -` resumes the partial file; progress is the file's size on disk.
fn fetch(job: &Job, part: &Path) -> Result<(), Failure> {
    job.set(State::Downloading);
    let size = job.entry.size;
    let mut failures = 0;
    loop {
        let have = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
        job.received.store(have, Ordering::Relaxed);
        if have == size {
            return Ok(());
        }
        if have > size {
            let _ = fs::remove_file(part);
            continue;
        }
        let mut child = Command::new("curl")
            .args(["-fL", "--silent", "--show-error", "--connect-timeout", "30", "--speed-limit", "1000", "--speed-time", "60", "-C", "-", "-A", USER_AGENT, "-o"])
            .arg(part)
            .arg(&job.entry.url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| Failure::Message(format!("curl is not installed ({e})")))?;
        let (mut window, mut window_start) = (have, Instant::now());
        let status = loop {
            if job.cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failure::Cancelled);
            }
            let now_size = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
            job.received.store(now_size, Ordering::Relaxed);
            if now_size > size {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failure::Message("download is larger than the catalog says".into()));
            }
            let el = window_start.elapsed().as_secs_f64();
            if el >= 2.0 {
                job.speed.store((now_size.saturating_sub(window) as f64 / el) as u64, Ordering::Relaxed);
                window = now_size;
                window_start = Instant::now();
            }
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) => std::thread::sleep(Duration::from_millis(250)),
                Err(e) => return Err(msg(e)),
            }
        };
        if status.success() {
            continue; // the size is checked at the top
        }
        let mut err = String::new();
        if let Some(mut e) = child.stderr.take() {
            let _ = e.read_to_string(&mut err);
        }
        if status.code() == Some(33) {
            let _ = fs::remove_file(part); // the server cannot resume; start over
            continue;
        }
        failures += 1;
        if failures > RETRIES {
            let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("curl failed");
            return Err(Failure::Message(format!("download failed: {}", last.chars().take(50).collect::<String>())));
        }
        for _ in 0..(3 * failures * 10) {
            if job.cancel.load(Ordering::Relaxed) {
                return Err(Failure::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn copy_cancellable(mut src: impl Read, dst: &Path, cancel: &AtomicBool) -> Result<(), Failure> {
    let mut out = File::create(dst).map_err(msg)?;
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Failure::Cancelled);
        }
        let n = src.read(&mut buf).map_err(msg)?;
        if n == 0 {
            return out.flush().map_err(msg);
        }
        out.write_all(&buf[..n]).map_err(msg)?;
    }
}

/// gzip and zip are done here; xz and bzip2 stream through the system tools (xz-utils, bzip2).
fn unpack(kind: &str, src: &Path, dst: &Path, cancel: &AtomicBool) -> Result<(), Failure> {
    match kind {
        "gz" => copy_cancellable(flate2::read::MultiGzDecoder::new(File::open(src).map_err(msg)?), dst, cancel),
        "zip" => {
            let mut z = zip::ZipArchive::new(File::open(src).map_err(msg)?).map_err(msg)?;
            let biggest = (0..z.len()).max_by_key(|i| z.by_index(*i).map(|f| f.size()).unwrap_or(0)).ok_or_else(|| msg("empty zip"))?;
            let member = z.by_index(biggest).map_err(msg)?;
            copy_cancellable(member, dst, cancel)
        }
        "xz" | "bz2" => {
            let tool = if kind == "xz" { "xz" } else { "bzip2" };
            let mut child = Command::new(tool)
                .args(["-dc"])
                .arg(src)
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| Failure::Message(format!("{tool} is not installed ({e})")))?;
            let out = child.stdout.take().ok_or_else(|| msg("no output"))?;
            let r = copy_cancellable(out, dst, cancel);
            if r.is_err() {
                let _ = child.kill();
            }
            let status = child.wait().map_err(msg)?;
            r?;
            if status.success() { Ok(()) } else { Err(msg(format!("{tool} failed"))) }
        }
        _ => Err(msg("unknown compression")),
    }
}

fn load_verified(dirs: &UserDirs) -> BTreeMap<String, Value> {
    fs::read_to_string(dirs.verified()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn record_verified(dirs: &UserDirs, path: &Path, sha256: &str) {
    use std::os::unix::fs::MetadataExt;
    let Ok(m) = fs::metadata(path) else { return };
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else { return };
    let mut all = load_verified(dirs);
    all.insert(name, json!({"sha256": sha256, "size": m.len(), "mtime": m.mtime(), "mtime_nsec": m.mtime_nsec()}));
    let _ = fs::create_dir_all(dirs.root.join("cache"));
    let tmp = dirs.verified().with_extension("tmp");
    if fs::write(&tmp, serde_json::to_string(&all).unwrap_or_default()).is_ok() {
        let _ = fs::rename(tmp, dirs.verified());
    }
}

/// Files that are still exactly as they were when their checksum matched.
pub fn verified_files(dirs: &UserDirs, expected: &[(String, String)]) -> Vec<String> {
    use std::os::unix::fs::MetadataExt;
    let all = load_verified(dirs);
    expected
        .iter()
        .filter(|(name, sha)| {
            let (Some(r), Ok(m)) = (all.get(name), fs::metadata(dirs.images().join(name))) else { return false };
            r["sha256"] == *sha && r["size"] == m.len() && r["mtime"] == m.mtime() && r["mtime_nsec"] == m.mtime_nsec()
        })
        .map(|(n, _)| n.clone())
        .collect()
}

pub fn part_path(dirs: &UserDirs, filename: &str) -> PathBuf {
    dirs.images().join(format!("{filename}.part"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flag() -> AtomicBool {
        AtomicBool::new(false)
    }

    #[test]
    fn sha256_known_value() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("f");
        fs::write(&p, "abc").unwrap();
        assert_eq!(sha256_file(&p, &flag()).ok().unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn unpacks_gzip_and_zip() {
        let t = tempfile::tempdir().unwrap();
        let data = vec![7u8; 5000];
        let gz = t.path().join("a.gz");
        let mut e = flate2::write::GzEncoder::new(File::create(&gz).unwrap(), flate2::Compression::default());
        e.write_all(&data).unwrap();
        e.finish().unwrap();
        let out = t.path().join("a.out");
        assert!(unpack("gz", &gz, &out, &flag()).is_ok());
        assert_eq!(fs::read(&out).unwrap(), data);

        let zp = t.path().join("a.zip");
        let mut w = zip::ZipWriter::new(File::create(&zp).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        w.start_file("small.txt", opts).unwrap();
        w.write_all(b"hi").unwrap();
        w.start_file("disk.img", opts).unwrap();
        w.write_all(&data).unwrap();
        w.finish().unwrap();
        let out2 = t.path().join("z.out");
        assert!(unpack("zip", &zp, &out2, &flag()).is_ok());
        assert_eq!(fs::read(&out2).unwrap(), data); // the largest member
    }

    #[test]
    fn unpack_can_be_cancelled() {
        let t = tempfile::tempdir().unwrap();
        let gz = t.path().join("a.gz");
        let mut e = flate2::write::GzEncoder::new(File::create(&gz).unwrap(), flate2::Compression::fast());
        e.write_all(&[1u8; 4096]).unwrap();
        e.finish().unwrap();
        let cancel = AtomicBool::new(true);
        assert!(matches!(unpack("gz", &gz, &t.path().join("o"), &cancel), Err(Failure::Cancelled)));
    }

    #[test]
    fn verified_record_is_invalidated_by_changes() {
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(t.path());
        dirs.ensure().unwrap();
        let p = dirs.images().join("x.iso");
        fs::write(&p, "one").unwrap();
        record_verified(&dirs, &p, "aa");
        let exp = [("x.iso".to_string(), "aa".to_string())];
        assert_eq!(verified_files(&dirs, &exp), ["x.iso"]);
        assert!(verified_files(&dirs, &[("x.iso".into(), "bb".into())]).is_empty());
        fs::write(&p, "changed!").unwrap();
        assert!(verified_files(&dirs, &exp).is_empty());
    }

    fn entry(id: &str, url: String, file: &str, size: u64, sha: &str, compression: Option<&str>) -> Entry {
        Entry {
            id: id.into(),
            name: id.into(),
            version: String::new(),
            category: "c".into(),
            arch: String::new(),
            description: String::new(),
            publisher: String::new(),
            url,
            filename: file.into(),
            size,
            sha256: sha.into(),
            compression: compression.map(str::to_owned),
            unpacked_size: None,
            mode: EntryMode::Disk,
        }
    }

    fn wait(d: &Downloads, id: &str) -> Info {
        for _ in 0..200 {
            if let Some(i) = d.list().into_iter().find(|i| i.id == id) {
                if !i.state.active() {
                    return i;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("download did not finish");
    }

    #[test]
    fn downloads_verifies_unpacks_and_rejects_bad_checksums() {
        if Command::new("curl").arg("--version").output().is_err() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(&t.path().join("home"));
        let d = Downloads::new(dirs.clone());
        let src = t.path().join("src");
        fs::create_dir(&src).unwrap();

        // plain file, right checksum
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(src.join("a.img"), &data).unwrap();
        let sha = hex(&Sha256::digest(&data));
        d.start(&entry("a", format!("file://{}/a.img", src.display()), "a.img", data.len() as u64, &sha, None)).unwrap();
        assert_eq!(wait(&d, "a").state, State::Done);
        assert_eq!(fs::read(dirs.images().join("a.img")).unwrap(), data);
        assert_eq!(verified_files(&dirs, &[("a.img".into(), sha.clone())]), ["a.img"]);

        // wrong checksum: discarded, nothing left behind
        d.start(&entry("b", format!("file://{}/a.img", src.display()), "b.img", data.len() as u64, &"0".repeat(64), None)).unwrap();
        let i = wait(&d, "b");
        assert_eq!((i.state, i.error.as_str()), (State::Error, "checksum mismatch; download discarded"));
        assert!(!dirs.images().join("b.img").exists() && !part_path(&dirs, "b.img").exists());

        // a download larger than the catalog says is refused
        d.start(&entry("c", format!("file://{}/a.img", src.display()), "c.img", 1000, &sha, None)).unwrap();
        assert_eq!(wait(&d, "c").state, State::Error);

        // gzip: checksum of the archive, the unpacked file lands in the folder
        let gz = src.join("g.img.gz");
        let mut e = flate2::write::GzEncoder::new(File::create(&gz).unwrap(), flate2::Compression::default());
        std::io::Write::write_all(&mut e, &data).unwrap();
        e.finish().unwrap();
        let gz_bytes = fs::read(&gz).unwrap();
        let gz_sha = hex(&Sha256::digest(&gz_bytes));
        let mut en = entry("g", format!("file://{}", gz.display()), "g.img.gz", gz_bytes.len() as u64, &gz_sha, Some("gz"));
        en.unpacked_size = Some(data.len() as u64);
        d.start(&en).unwrap();
        assert_eq!(wait(&d, "g").state, State::Done);
        assert_eq!(fs::read(dirs.images().join("g.img")).unwrap(), data);
        assert!(!part_path(&dirs, "g.img.gz").exists());

        // xz goes through the system tool
        if Command::new("xz").arg("--version").output().is_ok() {
            fs::write(src.join("x.img"), &data).unwrap();
            assert!(Command::new("xz").arg("-k").arg(src.join("x.img")).status().unwrap().success());
            let xz_bytes = fs::read(src.join("x.img.xz")).unwrap();
            let xz_sha = hex(&Sha256::digest(&xz_bytes));
            d.start(&entry("x", format!("file://{}/x.img.xz", src.display()), "x.img.xz", xz_bytes.len() as u64, &xz_sha, Some("xz"))).unwrap();
            assert_eq!(wait(&d, "x").state, State::Done);
            assert_eq!(fs::read(dirs.images().join("x.img")).unwrap(), data);
        }

        // finished entries can be dismissed
        d.dismiss("a");
        assert!(d.list().iter().all(|i| i.id != "a"));
    }

    #[test]
    fn shutdown_stops_curl_and_keeps_the_partial_file() {
        if Command::new("curl").arg("--version").output().is_err() || Command::new("python3").arg("--version").output().is_err() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(&t.path().join("home"));
        // A slow local server: sends 20 KB, then stalls.
        let script = "import socket,time,sys\ns=socket.socket();s.bind(('127.0.0.1',0));s.listen(1);print(s.getsockname()[1],flush=True)\nc,_=s.accept();c.recv(4096)\nc.sendall(b'HTTP/1.1 200 OK\\r\\nContent-Length: 1000000\\r\\n\\r\\n'+b'x'*20000)\ntime.sleep(30)\n";
        let mut server = Command::new("python3").args(["-c", script]).stdout(Stdio::piped()).spawn().unwrap();
        let mut port = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(server.stdout.take().unwrap()), &mut port).unwrap();
        let d = Downloads::new(dirs.clone());
        d.start(&entry("s", format!("http://127.0.0.1:{}/f.img", port.trim()), "f.img", 1_000_000, &"0".repeat(64), None)).unwrap();
        for _ in 0..100 {
            if fs::metadata(part_path(&dirs, "f.img")).map(|m| m.len() >= 16000).unwrap_or(false) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        d.shutdown();
        let _ = server.kill();
        assert!(!d.any_active());
        assert!(fs::metadata(part_path(&dirs, "f.img")).unwrap().len() >= 16000, "the partial file is kept");
        let out = Command::new("pgrep").args(["-f", "f.img"]).output();
        if let Ok(o) = out {
            assert!(String::from_utf8_lossy(&o.stdout).trim().is_empty(), "curl must not outlive shutdown");
        }
    }

    #[test]
    fn the_list_waits_until_it_is_started() {
        if Command::new("curl").arg("--version").output().is_err() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(&t.path().join("home"));
        let d = Downloads::new(dirs.clone());
        let data = vec![9u8; 50_000];
        let src = t.path().join("l.img");
        fs::write(&src, &data).unwrap();
        let sha = hex(&Sha256::digest(&data));
        let e = |id: &str, file: &str| entry(id, format!("file://{}", src.display()), file, 50_000, &sha, None);
        d.add_to_list(&e("l1", "l1.img")).unwrap();
        d.add_to_list(&e("l2", "l2.img")).unwrap();
        d.add_to_list(&e("l1", "l1.img")).unwrap(); // twice: still one entry
        std::thread::sleep(Duration::from_millis(400));
        let l = d.list();
        assert_eq!(l.len(), 2);
        assert!(l.iter().all(|i| i.state == State::Listed), "nothing starts by itself");
        assert!(!d.any_active() && !dirs.images().join("l1.img").exists());
        assert_eq!(d.start_list(), 2);
        assert_eq!(wait(&d, "l1").state, State::Done);
        assert_eq!(wait(&d, "l2").state, State::Done);
        assert!(dirs.images().join("l1.img").exists() && dirs.images().join("l2.img").exists());
        // "download now" on an entry that is in the list starts just that one
        d.add_to_list(&e("l3", "l3.img")).unwrap();
        d.start(&e("l3", "l3.img")).unwrap();
        assert_eq!(wait(&d, "l3").state, State::Done);
    }
}
