// SPDX-License-Identifier: MIT
//! Image downloads that outlive the app: resume, SHA-256 check, unpacking. One download at a time (Wi-Fi and the SD card
//! gain nothing from more). The checksum is of the file as published, so it is checked before unpacking.
//!
//! The app does not download: it writes a small job file per image (`cache/downloads/<id>.json`) and makes sure a
//! worker is running. The worker is the app's own binary started as `--download-worker`, under a transient user unit of
//! systemd, so it lives outside the app's own control group and goes on when the app is closed. The app reads the job
//! files to show the progress, and picks the downloads up again when it is reopened. A job is cancelled by deleting its
//! file. At most one worker runs: it holds a lock (`worker.lock`).

use crate::catalog::{Entry, EntryMode, USER_AGENT};
use crate::paths::UserDirs;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How many times a download is retried when the server refuses it (an HTTP error); a network that is down is retried
/// for as long as `WorkerOptions::stall_limit`.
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
    /// It was running and the worker is gone (the device was restarted, the worker was killed): `resume` goes on.
    Interrupted,
}

impl State {
    pub fn active(self) -> bool {
        matches!(self, State::Queued | State::Downloading | State::Verifying | State::Unpacking)
    }

    fn as_str(self) -> &'static str {
        match self {
            State::Listed => "listed",
            State::Queued => "queued",
            State::Downloading => "downloading",
            State::Verifying => "verifying",
            State::Unpacking => "unpacking",
            State::Done => "done",
            State::Error => "error",
            State::Interrupted => "interrupted",
        }
    }

    fn parse(s: &str) -> State {
        match s {
            "listed" => State::Listed,
            "queued" => State::Queued,
            "downloading" => State::Downloading,
            "verifying" => State::Verifying,
            "unpacking" => State::Unpacking,
            "done" => State::Done,
            "interrupted" => State::Interrupted,
            _ => State::Error,
        }
    }

    /// The states in which a worker is busy with the job.
    fn running(self) -> bool {
        matches!(self, State::Downloading | State::Verifying | State::Unpacking)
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
    /// What the worker is waiting for, if anything ("waiting for the network").
    pub note: String,
}

// ---- the job files ------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
struct JobFile {
    entry: Entry,
    state: String,
    /// When it was queued, in microseconds: the order of the queue.
    order: u64,
    received: u64,
    speed: u64,
    error: String,
    note: String,
    /// Last write by the worker, in seconds since 1970.
    updated: f64,
}

pub fn jobs_dir(dirs: &UserDirs) -> PathBuf {
    dirs.root.join("cache").join("downloads")
}

fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.') && !id.starts_with('.')
}

fn job_path(dirs: &UserDirs, id: &str) -> PathBuf {
    jobs_dir(dirs).join(format!("{id}.json"))
}

fn now_secs() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn read_job(path: &Path) -> Option<JobFile> {
    let j: JobFile = serde_json::from_str(&fs::read_to_string(path).ok()?).ok()?;
    safe_id(&j.entry.id).then_some(j)
}

fn write_job(dirs: &UserDirs, j: &JobFile) -> std::io::Result<()> {
    let dir = jobs_dir(dirs);
    fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!("{}.tmp", j.entry.id));
    fs::write(&tmp, serde_json::to_string(j).unwrap_or_default())?;
    fs::rename(tmp, job_path(dirs, &j.entry.id))
}

fn all_jobs(dirs: &UserDirs) -> Vec<JobFile> {
    let Ok(rd) = fs::read_dir(jobs_dir(dirs)) else { return Vec::new() };
    let mut jobs: Vec<JobFile> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).filter_map(|p| read_job(&p)).collect();
    jobs.sort_by_key(|j| j.order);
    jobs
}

// ---- the worker lock and the journal ------------------------------------------------------------------------

fn lock_file(dirs: &UserDirs) -> Option<File> {
    fs::create_dir_all(jobs_dir(dirs)).ok()?;
    OpenOptions::new().create(true).read(true).write(true).truncate(false).open(jobs_dir(dirs).join("worker.lock")).ok()
}

/// True when a worker holds the lock. It only asks: it never takes the lock (see `sys::lock_is_held`).
pub fn worker_running(dirs: &UserDirs) -> bool {
    lock_file(dirs).is_some_and(|f| crate::sys::lock_is_held(&f))
}

/// Takes the worker lock (it lives as long as the returned file is open; it goes if the process dies).
fn acquire_worker_lock(dirs: &UserDirs) -> Option<File> {
    let f = lock_file(dirs)?;
    crate::sys::try_lock(&f).then_some(f)
}

fn current_path(dirs: &UserDirs) -> PathBuf {
    jobs_dir(dirs).join("current")
}

/// The id of the job a worker is busy with right now, if a worker is running.
fn job_in_progress(dirs: &UserDirs) -> Option<String> {
    if !worker_running(dirs) {
        return None;
    }
    fs::read_to_string(current_path(dirs)).ok().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

/// Appends a line to the worker's journal (`cache/downloads/worker.log`), which keeps itself small.
fn log(dirs: &UserDirs, line: &str) {
    let _ = fs::create_dir_all(jobs_dir(dirs));
    let path = jobs_dir(dirs).join("worker.log");
    if fs::metadata(&path).map(|m| m.len() > 64 * 1024).unwrap_or(false) {
        if let Ok(text) = fs::read_to_string(&path) {
            let keep: String = text.lines().rev().take(80).collect::<Vec<_>>().into_iter().rev().map(|l| format!("{l}\n")).collect();
            let _ = fs::write(&path, keep);
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{:.0} {line}", now_secs());
    }
}

// ---- the client (the app) -----------------------------------------------------------------------------------

/// Starts a worker. The default runs the app's own binary under a transient user unit of systemd (so that it outlives
/// the app), or detached in its own process group when systemd is not there.
fn spawn_worker_process(dirs: &UserDirs) {
    if let Ok(exe) = std::env::current_exe() {
        spawn_worker_exe(&exe, dirs);
    }
}

/// Starts a worker from the binary `exe` (the app's, which understands `--download-worker`).
pub fn spawn_worker_exe(exe: &Path, dirs: &UserDirs) {
    let quiet = |c: &mut Command| {
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    };
    let mut unit = Command::new("systemd-run");
    unit.args(["--user", "--collect", "--quiet", "--unit=zeromount-downloads"]).arg(exe).arg("--download-worker").arg("--root").arg(&dirs.root);
    quiet(&mut unit);
    if unit.status().map(|s| s.success()).unwrap_or(false) {
        return;
    }
    use std::os::unix::process::CommandExt;
    let mut direct = Command::new(exe);
    direct.arg("--download-worker").arg("--root").arg(&dirs.root).process_group(0);
    quiet(&mut direct);
    if let Ok(child) = direct.spawn() {
        if let Ok(mut own) = OWN_WORKERS.lock() {
            own.push(child);
        }
    }
}

/// The workers this process started itself (without systemd).
static OWN_WORKERS: std::sync::Mutex<Vec<std::process::Child>> = std::sync::Mutex::new(Vec::new());

/// Stops those workers (curl goes with them). The download one of them was busy with goes back to the queue, so that
/// it starts again by itself at the next launch.
pub fn stop_own_workers(dirs: &UserDirs) {
    let Ok(mut own) = OWN_WORKERS.lock() else { return };
    let mut busy = None;
    for mut child in own.drain(..) {
        if matches!(child.try_wait(), Ok(None)) {
            busy = busy.or_else(|| job_in_progress(dirs)); // asked while the worker still holds its lock
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    if let Some(id) = busy {
        requeue(dirs, &id);
    }
}

fn requeue(dirs: &UserDirs, id: &str) {
    let Some(mut job) = read_job(&job_path(dirs, id)) else { return };
    if State::parse(&job.state).running() {
        job.state = State::Queued.as_str().into();
        job.speed = 0;
        job.note.clear();
        let _ = write_job(dirs, &job);
    }
}

#[derive(Clone)]
pub struct Downloads {
    dirs: UserDirs,
    spawn: Arc<dyn Fn(&UserDirs) + Send + Sync>,
}

pub use crate::sys::free_bytes;

impl Downloads {
    /// The downloads of `dirs`; queued jobs left by an earlier run get a worker again.
    pub fn new(dirs: UserDirs) -> Self {
        Self::with_spawner(dirs, Arc::new(spawn_worker_process))
    }

    /// Like `new`, with another way to start the worker (tests run it on a thread).
    pub fn with_spawner(dirs: UserDirs, spawn: Arc<dyn Fn(&UserDirs) + Send + Sync>) -> Self {
        let d = Self { dirs, spawn };
        d.poke();
        d
    }

    /// Starts a worker if there is queued work and none is running.
    pub fn poke(&self) {
        if all_jobs(&self.dirs).iter().any(|j| State::parse(&j.state) == State::Queued) && !worker_running(&self.dirs) {
            (self.spawn)(&self.dirs);
        }
    }

    pub fn list(&self) -> Vec<Info> {
        let jobs = all_jobs(&self.dirs);
        let busy = if jobs.iter().any(|j| State::parse(&j.state).running()) { job_in_progress(&self.dirs) } else { None };
        jobs.into_iter()
            .map(|j| {
                let mut state = State::parse(&j.state);
                if state.running() && busy.as_deref() != Some(j.entry.id.as_str()) {
                    state = State::Interrupted; // it was running and nobody is working on it any more
                }
                Info { id: j.entry.id.clone(), name: j.entry.name.clone(), state, received: j.received, total: j.entry.size, speed: j.speed, error: j.error, note: j.note }
            })
            .collect()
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

    /// Starts everything that is waiting: the list, in the order it was added, and the interrupted downloads. Makes sure
    /// a worker is running for what is already queued. Returns how many were set going or are queued.
    pub fn start_list(&self) -> usize {
        let mut n = 0;
        for mut j in all_jobs(&self.dirs) {
            let st = State::parse(&j.state);
            if st == State::Queued {
                n += 1; // already asked for: it only needs a worker, which `poke` below makes sure of
            } else if st == State::Listed || (st == State::Interrupted && job_in_progress(&self.dirs).as_deref() != Some(j.entry.id.as_str())) {
                j.state = State::Queued.as_str().into();
                if write_job(&self.dirs, &j).is_ok() {
                    n += 1;
                }
            }
        }
        self.poke();
        n
    }

    fn enqueue(&self, entry: &Entry, initial: State) -> Result<(), String> {
        if !safe_id(&entry.id) {
            return Err("unsafe entry id".into());
        }
        self.dirs.ensure().map_err(|e| e.to_string())?;
        let have = fs::metadata(part_path(&self.dirs, &entry.filename)).map(|m| m.len()).unwrap_or(0);
        let free = free_bytes(&self.dirs.images()).unwrap_or(u64::MAX);
        if free + have < entry.space_needed() + 64 * 1024 * 1024 {
            return Err("not enough free space".into());
        }
        if let Some(mut j) = read_job(&job_path(&self.dirs, &entry.id)) {
            let cur = State::parse(&j.state);
            // A file that says "running" while no worker is busy with it is a download that was cut off: not running.
            let live = cur == State::Queued || cur == State::Listed || (cur.running() && job_in_progress(&self.dirs).as_deref() == Some(j.entry.id.as_str()));
            if live {
                if initial == State::Queued && cur == State::Listed {
                    j.state = State::Queued.as_str().into(); // "download now" on something already in the list
                    write_job(&self.dirs, &j).map_err(|e| e.to_string())?;
                    self.poke();
                }
                return Ok(());
            }
        }
        let order = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_micros() as u64).unwrap_or(0);
        let j = JobFile { entry: entry.clone(), state: initial.as_str().into(), order, received: have, speed: 0, error: String::new(), note: String::new(), updated: now_secs() };
        write_job(&self.dirs, &j).map_err(|e| e.to_string())?;
        if initial == State::Queued {
            self.poke();
        }
        Ok(())
    }

    /// Goes on with a download that failed or was interrupted: its partial file is kept, so it resumes where it stopped.
    pub fn resume(&self, id: &str) {
        if let Some(mut j) = read_job(&job_path(&self.dirs, id)) {
            j.state = State::Queued.as_str().into();
            j.error.clear();
            j.note.clear();
            let _ = write_job(&self.dirs, &j);
            self.poke();
        }
    }

    /// Cancels a download: its job file goes (a running worker notices and stops) and so does its partial file.
    pub fn cancel(&self, id: &str) {
        if let Some(j) = read_job(&job_path(&self.dirs, id)) {
            // The job file goes (a worker busy with it notices and stops curl) and so does the partial file.
            let _ = fs::remove_file(job_path(&self.dirs, id));
            let _ = fs::remove_file(part_path(&self.dirs, &j.entry.filename));
        }
    }

    /// Removes a finished, failed or interrupted entry from the list (a running one is left alone).
    pub fn dismiss(&self, id: &str) {
        if let Some(j) = self.list().into_iter().find(|i| i.id == id) {
            if !j.state.active() {
                let _ = fs::remove_file(job_path(&self.dirs, id));
            }
        }
    }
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


/// Writes sample jobs (state, bytes received, error) for screenshots (`--demo`); the app itself never calls this.
pub fn write_demo_jobs(dirs: &UserDirs, jobs: &[(Entry, &str, u64, &str)]) {
    let _ = fs::remove_dir_all(jobs_dir(dirs));
    for (i, (entry, state, received, error)) in jobs.iter().enumerate() {
        let j = JobFile { entry: entry.clone(), state: (*state).into(), order: i as u64 + 1, received: *received, speed: if *state == "downloading" { 695_813 } else { 0 }, error: (*error).into(), note: String::new(), updated: 1.0 };
        let _ = write_job(dirs, &j);
    }
}

// ---- the worker -----------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub struct WorkerOptions {
    /// The worker ends when it has had nothing to do for this long.
    pub idle_exit: Duration,
    /// The first wait before trying again; it grows with each failure (up to 30 seconds).
    pub retry_base: Duration,
    /// A download that has received nothing for this long is given up.
    pub stall_limit: Duration,
}

impl Default for WorkerOptions {
    fn default() -> Self {
        WorkerOptions { idle_exit: Duration::from_secs(5), retry_base: Duration::from_secs(3), stall_limit: Duration::from_secs(30 * 60) }
    }
}

struct Job {
    entry: Entry,
    state: Mutex<(State, String)>,
    note: Mutex<String>,
    received: AtomicU64,
    speed: AtomicU64,
    cancel: AtomicBool,
}

impl Job {
    fn new(entry: Entry) -> Self {
        Job { entry, state: Mutex::new((State::Queued, String::new())), note: Mutex::new(String::new()), received: AtomicU64::new(0), speed: AtomicU64::new(0), cancel: AtomicBool::new(false) }
    }
    fn set(&self, s: State) {
        self.state.lock().unwrap().0 = s;
    }
    fn say(&self, note: &str) {
        *self.note.lock().unwrap() = note.to_owned();
    }
}

/// Runs the jobs queued in `dirs`, one after the other, then ends when it has been idle for a while. Does nothing if
/// another worker is already running.
pub fn run_worker(dirs: &UserDirs, opts: WorkerOptions) {
    let Some(_lock) = acquire_worker_lock(dirs) else { return };
    log(dirs, "worker started");
    let mut idle_since = Instant::now();
    loop {
        let next = all_jobs(dirs).into_iter().find(|j| State::parse(&j.state) == State::Queued);
        match next {
            Some(j) => {
                run_one(dirs, j, opts);
                idle_since = Instant::now();
            }
            None if idle_since.elapsed() >= opts.idle_exit => break,
            None => std::thread::sleep(Duration::from_millis(250)),
        }
    }
    log(dirs, "worker ended (nothing left to do)");
}

fn run_one(dirs: &UserDirs, file: JobFile, opts: WorkerOptions) {
    let id = file.entry.id.clone();
    let path = job_path(dirs, &id);
    let job = Job::new(file.entry.clone());
    let mut file = file;
    log(dirs, &format!("start {id} ({} bytes)", file.entry.size));
    let _ = fs::write(current_path(dirs), &id);
    let result = std::thread::scope(|s| {
        let h = s.spawn(|| process(dirs, &job, opts));
        loop {
            std::thread::sleep(Duration::from_millis(300));
            if h.is_finished() {
                break;
            }
            if !path.exists() {
                job.cancel.store(true, Ordering::Relaxed); // the job file was deleted: the user cancelled it
                continue;
            }
            let (state, error) = job.state.lock().unwrap().clone();
            file.state = state.as_str().into();
            file.error = error;
            file.note = job.note.lock().unwrap().clone();
            file.received = job.received.load(Ordering::Relaxed);
            file.speed = job.speed.load(Ordering::Relaxed);
            file.updated = now_secs();
            let _ = write_job(dirs, &file);
        }
        h.join().unwrap_or_else(|_| Err(Failure::Message("the download crashed".into())))
    });
    let _ = fs::remove_file(current_path(dirs));
    let part = part_path(dirs, &file.entry.filename);
    match result {
        Ok(()) => {
            log(dirs, &format!("done {id}"));
            if path.exists() {
                file.state = State::Done.as_str().into();
                file.received = file.entry.size;
                file.speed = 0;
                file.note.clear();
                file.updated = now_secs();
                let _ = write_job(dirs, &file);
            }
        }
        Err(Failure::Cancelled) => {
            log(dirs, &format!("cancelled {id}"));
            let _ = fs::remove_file(&part); // cancelled by the user: nothing to resume
            let _ = fs::remove_file(&path);
        }
        Err(Failure::Message(m)) => {
            log(dirs, &format!("failed {id}: {m}"));
            if m.contains("checksum") || m.contains("larger") {
                let _ = fs::remove_file(&part);
            }
            if path.exists() {
                file.state = State::Error.as_str().into();
                file.error = m;
                file.note.clear();
                file.speed = 0;
                file.updated = now_secs();
                let _ = write_job(dirs, &file);
            }
        }
    }
}

fn process(dirs: &UserDirs, job: &Job, opts: WorkerOptions) -> Result<(), Failure> {
    let entry = &job.entry;
    if !safe_id(&entry.id) || entry.filename.contains('/') || entry.filename.starts_with('.') {
        return Err(Failure::Message("unsafe file name".into()));
    }
    dirs.ensure().map_err(msg)?;
    let part = part_path(dirs, &entry.filename);
    let have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if free_bytes(&dirs.images()).is_some_and(|f| f + have < entry.space_needed() + 64 * 1024 * 1024) {
        return Err(Failure::Message("not enough free space".into()));
    }
    fetch(job, &part, opts)?;
    job.set(State::Verifying);
    let digest = sha256_file(&part, &job.cancel)?;
    if digest != entry.sha256 {
        return Err(Failure::Message("checksum mismatch; download discarded".into()));
    }
    let final_path = dirs.images().join(entry.final_filename());
    if let Some(kind) = &entry.compression {
        job.set(State::Unpacking);
        let tmp = final_path.with_extension("unpack");
        let r = unpack(kind, &part, &tmp, &job.cancel);
        if r.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        r?;
        fs::rename(&tmp, &final_path).map_err(msg)?;
        let _ = fs::remove_file(&part);
    } else {
        fs::rename(&part, &final_path).map_err(msg)?;
    }
    record_verified(dirs, &final_path, &entry.sha256);
    if entry.mode == EntryMode::File {
        // Files meant for the computer go into the files drive's shared folder when it is attached.
        let shared = dirs.shared();
        if crate::drive::is_attached(&shared) {
            let _ = fs::copy(&final_path, shared.join(entry.final_filename()));
        }
    }
    Ok(())
}

/// Did curl fail because the network is not there (worth waiting for) rather than because the server said no?
fn is_network_error(code: Option<i32>) -> bool {
    // 5, 6 resolve, 7 connect, 18 partial file, 28 timeout, 35 TLS, 52 empty reply, 55 send, 56 receive, 92 HTTP/2 stream
    code.is_none() || matches!(code, Some(5 | 6 | 7 | 18 | 28 | 35 | 52 | 55 | 56 | 92))
}

/// Downloads with curl (on the image; it also resolves names, which a static Rust build cannot do reliably on another
/// glibc). `-C -` resumes the partial file; progress is the file's size on disk. A network that goes away (Wi-Fi) is
/// waited for: curl is started again with a growing pause until data flows, and the download is only given up after
/// `stall_limit` without a byte. A server that refuses is tried `RETRIES` times.
fn fetch(job: &Job, part: &Path, opts: WorkerOptions) -> Result<(), Failure> {
    job.set(State::Downloading);
    let size = job.entry.size;
    let (mut refused, mut outages) = (0u32, 0u32);
    let mut last_data = Instant::now();
    loop {
        let have = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
        job.received.store(have, Ordering::Relaxed);
        if have == size {
            job.say("");
            return Ok(());
        }
        if have > size {
            let _ = fs::remove_file(part);
            continue;
        }
        let mut cmd = Command::new("curl");
        cmd.args(["-fL", "--silent", "--show-error", "--connect-timeout", "30", "--speed-limit", "1000", "--speed-time", "60", "-C", "-", "-A", USER_AGENT, "-o"])
            .arg(part)
            .arg(&job.entry.url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        // If the worker dies, curl must not live on writing the partial file: the next worker would start a second curl
        // on it. The kernel kills curl when its parent thread goes (PR_SET_PDEATHSIG).
        crate::sys::die_with_parent(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| Failure::Message(format!("curl is not installed ({e})")))?;
        let (mut window, mut window_start, mut seen) = (have, Instant::now(), have);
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
            if now_size > seen {
                seen = now_size;
                last_data = Instant::now();
                outages = 0;
                job.say("");
            } else if last_data.elapsed() > opts.stall_limit {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failure::Message("download stalled: nothing received".into()));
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
        let pause = if is_network_error(status.code()) {
            outages += 1;
            job.speed.store(0, Ordering::Relaxed);
            job.say("waiting for the network");
            opts.retry_base * outages.min(10)
        } else {
            refused += 1;
            if refused > RETRIES {
                let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("curl failed");
                return Err(Failure::Message(format!("download failed: {}", last.chars().take(50).collect::<String>())));
            }
            opts.retry_base * refused
        };
        let until = Instant::now() + pause.min(Duration::from_secs(30));
        while Instant::now() < until {
            if job.cancel.load(Ordering::Relaxed) {
                return Err(Failure::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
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
    fn closing_puts_the_download_in_progress_back_in_the_queue() {
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(t.path());
        dirs.ensure().unwrap();
        fs::create_dir_all(jobs_dir(&dirs)).unwrap();
        let entry = crate::catalog::bundled().entries.remove(0);
        let id = entry.id.clone();
        let job = JobFile { entry, state: State::Downloading.as_str().into(), order: 1, received: 5, speed: 3, error: String::new(), note: String::new(), updated: 0.0 };
        write_job(&dirs, &job).unwrap();
        fs::write(current_path(&dirs), &id).unwrap();
        let _held = acquire_worker_lock(&dirs).unwrap(); // stands for the lock of the living worker
        OWN_WORKERS.lock().unwrap().push(std::process::Command::new("sleep").arg("30").spawn().unwrap());
        stop_own_workers(&dirs);
        assert_eq!(State::parse(&read_job(&job_path(&dirs, &id)).unwrap().state), State::Queued);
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

    fn quick() -> WorkerOptions {
        WorkerOptions { idle_exit: Duration::from_millis(400), retry_base: Duration::from_millis(30), stall_limit: Duration::from_secs(4) }
    }

    /// A client whose worker runs on a thread of the test instead of a process.
    fn client(dirs: &UserDirs) -> Downloads {
        Downloads::with_spawner(
            dirs.clone(),
            Arc::new(|d: &UserDirs| {
                let d = d.clone();
                std::thread::spawn(move || run_worker(&d, quick()));
            }),
        )
    }

    fn wait(d: &Downloads, id: &str) -> Info {
        for _ in 0..300 {
            if let Some(i) = d.list().into_iter().find(|i| i.id == id) {
                if !i.state.active() {
                    return i;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("download did not finish: {:?}", d.list());
    }

    fn have_tools() -> bool {
        Command::new("curl").arg("--version").output().is_ok()
    }

    fn sha_of(data: &[u8]) -> String {
        hex(&Sha256::digest(data))
    }

    #[test]
    fn downloads_verifies_unpacks_and_rejects_bad_checksums() {
        if !have_tools() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(&t.path().join("home"));
        let d = client(&dirs);
        let src = t.path().join("src");
        fs::create_dir(&src).unwrap();

        // plain file, right checksum
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(src.join("a.img"), &data).unwrap();
        let sha = sha_of(&data);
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
        e.write_all(&data).unwrap();
        e.finish().unwrap();
        let gz_bytes = fs::read(&gz).unwrap();
        let mut en = entry("g", format!("file://{}", gz.display()), "g.img.gz", gz_bytes.len() as u64, &sha_of(&gz_bytes), Some("gz"));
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
            d.start(&entry("x", format!("file://{}/x.img.xz", src.display()), "x.img.xz", xz_bytes.len() as u64, &sha_of(&xz_bytes), Some("xz"))).unwrap();
            assert_eq!(wait(&d, "x").state, State::Done);
            assert_eq!(fs::read(dirs.images().join("x.img")).unwrap(), data);
        }

        // finished entries can be dismissed
        d.dismiss("a");
        assert!(d.list().iter().all(|i| i.id != "a"));
    }

    #[test]
    fn the_list_waits_until_it_is_started() {
        if !have_tools() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(&t.path().join("home"));
        let d = client(&dirs);
        let data = vec![9u8; 50_000];
        let src = t.path().join("l.img");
        fs::write(&src, &data).unwrap();
        let sha = sha_of(&data);
        let e = |id: &str, file: &str| entry(id, format!("file://{}", src.display()), file, 50_000, &sha, None);
        d.add_to_list(&e("l1", "l1.img")).unwrap();
        d.add_to_list(&e("l2", "l2.img")).unwrap();
        d.add_to_list(&e("l1", "l1.img")).unwrap(); // twice: still one entry
        std::thread::sleep(Duration::from_millis(600));
        let l = d.list();
        assert_eq!(l.len(), 2);
        assert!(l.iter().all(|i| i.state == State::Listed), "nothing starts by itself");
        assert!(!d.any_active() && !worker_running(&dirs) && !dirs.images().join("l1.img").exists());
        assert_eq!(d.start_list(), 2);
        assert_eq!(wait(&d, "l1").state, State::Done);
        assert_eq!(wait(&d, "l2").state, State::Done);
        assert!(dirs.images().join("l1.img").exists() && dirs.images().join("l2.img").exists());
        // "download now" on an entry that is in the list starts just that one
        d.add_to_list(&e("l3", "l3.img")).unwrap();
        d.start(&e("l3", "l3.img")).unwrap();
        assert_eq!(wait(&d, "l3").state, State::Done);
        // a listed entry can be cancelled before it starts
        d.add_to_list(&e("l4", "l4.img")).unwrap();
        d.cancel("l4");
        assert!(d.list().iter().all(|i| i.id != "l4"));
    }

    /// A server that sends a little and then stalls, to have a download in progress.
    fn slow_server() -> (std::process::Child, String) {
        let script = "import socket,time\ns=socket.socket();s.bind(('127.0.0.1',0));s.listen(1);print(s.getsockname()[1],flush=True)\nc,_=s.accept();c.recv(4096)\nc.sendall(b'HTTP/1.1 200 OK\\r\\nContent-Length: 1000000\\r\\n\\r\\n'+b'x'*40000)\ntime.sleep(60)\n";
        let mut server = Command::new("python3").args(["-c", script]).stdout(Stdio::piped()).spawn().unwrap();
        let mut port = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(server.stdout.take().unwrap()), &mut port).unwrap();
        (server, format!("http://127.0.0.1:{}/f.img", port.trim()))
    }

    #[test]
    fn the_worker_goes_on_without_the_app_and_a_new_app_finds_the_download() {
        if !have_tools() || Command::new("python3").arg("--version").output().is_err() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(&t.path().join("home"));
        let (mut server, url) = slow_server();
        let d = client(&dirs);
        d.start(&entry("s", url, "f.img", 1_000_000, &"0".repeat(64), None)).unwrap();
        for _ in 0..100 {
            if d.list().first().is_some_and(|i| i.received >= 16_000) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(d); // the app is closed
        std::thread::sleep(Duration::from_millis(700));
        let d2 = client(&dirs); // and opened again
        let i = d2.list().into_iter().next().expect("the download is still there");
        assert_eq!(i.state, State::Downloading, "the worker kept going");
        assert!(i.received >= 16_000, "{} bytes", i.received);
        assert!(worker_running(&dirs));
        d2.cancel("s");
        for _ in 0..100 {
            if !part_path(&dirs, "f.img").exists() && !worker_running(&dirs) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(d2.list().is_empty(), "cancelled: the job is gone");
        assert!(!part_path(&dirs, "f.img").exists(), "and so is its partial file");
        let _ = server.kill();
        let out = Command::new("pgrep").args(["-f", "127.0.0.1.*f.img"]).output();
        if let Ok(o) = out {
            assert!(String::from_utf8_lossy(&o.stdout).trim().is_empty(), "curl must not be left running");
        }
    }

    #[test]
    fn a_download_whose_worker_is_gone_is_interrupted_and_resumes_where_it_stopped() {
        if !have_tools() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(&t.path().join("home"));
        dirs.ensure().unwrap();
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
        let src = t.path().join("r.img");
        fs::write(&src, &data).unwrap();
        let en = entry("r", format!("file://{}", src.display()), "r.img", data.len() as u64, &sha_of(&data), None);
        // What a worker leaves behind when the device is switched off in the middle: a job "downloading", and a part.
        fs::write(part_path(&dirs, "r.img"), &data[..120_000]).unwrap();
        let j = JobFile { entry: en, state: "downloading".into(), order: 1, received: 120_000, speed: 1000, error: String::new(), note: String::new(), updated: 1.0 };
        write_job(&dirs, &j).unwrap();
        let d = client(&dirs);
        let i = d.list().into_iter().next().unwrap();
        assert_eq!((i.state, i.received), (State::Interrupted, 120_000));
        assert!(!i.state.active(), "an interrupted download is not running");
        d.resume("r");
        assert_eq!(wait(&d, "r").state, State::Done);
        assert_eq!(fs::read(dirs.images().join("r.img")).unwrap(), data, "completed from the partial file, checksum right");
    }

    #[test]
    fn starting_or_cancelling_a_cut_off_download_works_like_for_an_interrupted_one() {
        if !have_tools() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(&t.path().join("home"));
        dirs.ensure().unwrap();
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 247) as u8).collect();
        let src = t.path().join("c.img");
        fs::write(&src, &data).unwrap();
        let en = entry("c", format!("file://{}", src.display()), "c.img", data.len() as u64, &sha_of(&data), None);
        let stale = |received: usize| {
            fs::write(part_path(&dirs, "c.img"), &data[..received]).unwrap();
            write_job(&dirs, &JobFile { entry: en.clone(), state: "downloading".into(), order: 1, received: received as u64, speed: 5, error: String::new(), note: String::new(), updated: 1.0 }).unwrap();
        };
        let d = client(&dirs);
        // "Download" again from the catalog: it goes on from the partial file instead of being ignored.
        stale(80_000);
        assert_eq!(d.list()[0].state, State::Interrupted);
        d.start(&en).unwrap();
        assert_eq!(wait(&d, "c").state, State::Done);
        assert_eq!(fs::read(dirs.images().join("c.img")).unwrap(), data);
        d.dismiss("c");
        fs::remove_file(dirs.images().join("c.img")).unwrap();
        // Cancelling it throws the partial file away too: no worker will do that for it.
        stale(80_000);
        d.cancel("c");
        assert!(d.list().is_empty());
        assert!(!part_path(&dirs, "c.img").exists());
    }

    #[test]
    fn a_network_that_is_down_is_waited_for_and_the_download_then_completes() {
        if !have_tools() || Command::new("python3").arg("--version").output().is_err() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(&t.path().join("home"));
        let src = t.path().join("srv");
        fs::create_dir(&src).unwrap();
        let data: Vec<u8> = (0..120_000u32).map(|i| (i % 249) as u8).collect();
        fs::write(src.join("n.img"), &data).unwrap();
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let d = client(&dirs);
        d.start(&entry("n", format!("http://127.0.0.1:{port}/n.img"), "n.img", data.len() as u64, &sha_of(&data), None)).unwrap();
        // Nothing listens yet: it waits and says so, instead of failing.
        std::thread::sleep(Duration::from_millis(1500));
        let i = d.list().into_iter().next().unwrap();
        assert_eq!(i.state, State::Downloading, "{i:?}");
        assert_eq!(i.note, "waiting for the network");
        // The network comes back.
        let mut server = Command::new("python3").args(["-m", "http.server", &port.to_string(), "--bind", "127.0.0.1", "--directory"]).arg(&src).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let i = wait(&d, "n");
        let _ = server.kill();
        assert_eq!(i.state, State::Done, "{i:?}");
        assert_eq!(fs::read(dirs.images().join("n.img")).unwrap(), data);
    }

    #[test]
    fn a_server_that_refuses_ends_in_an_error_that_can_be_retried() {
        if !have_tools() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(&t.path().join("home"));
        let d = client(&dirs);
        d.start(&entry("m", format!("file://{}/missing.img", t.path().display()), "m.img", 1000, &"0".repeat(64), None)).unwrap();
        let i = wait(&d, "m");
        assert_eq!(i.state, State::Error);
        assert!(i.error.starts_with("download failed"), "{}", i.error);
        d.resume("m");
        assert_eq!(wait(&d, "m").state, State::Error, "it was queued again and failed again");
        assert!(d.list().len() == 1);
    }

    #[test]
    fn only_one_worker_runs_and_unsafe_ids_are_refused() {
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(&t.path().join("home"));
        let held = acquire_worker_lock(&dirs).expect("the first worker gets the lock");
        assert!(worker_running(&dirs));
        assert!(acquire_worker_lock(&dirs).is_none(), "a second one does not");
        let start = Instant::now();
        run_worker(&dirs, quick()); // returns at once
        assert!(start.elapsed() < Duration::from_millis(300));
        drop(held);
        assert!(!worker_running(&dirs));
        let d = client(&dirs);
        let bad = entry("../escape", "file:///x".into(), "x.img", 10, &"0".repeat(64), None);
        assert!(d.start(&bad).is_err());
        assert!(d.add_to_list(&entry("a/b", "file:///x".into(), "x.img", 10, &"0".repeat(64), None)).is_err());
    }

    #[test]
    fn every_catalog_entry_survives_being_written_as_a_job() {
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(&t.path().join("home"));
        for (n, e) in crate::catalog::bundled().entries.into_iter().enumerate() {
            let j = JobFile { entry: e.clone(), state: "listed".into(), order: n as u64, received: 0, speed: 0, error: String::new(), note: String::new(), updated: 1.0 };
            write_job(&dirs, &j).unwrap();
            let back = read_job(&job_path(&dirs, &e.id)).unwrap_or_else(|| panic!("{} cannot be read back", e.id));
            assert_eq!(back.entry, e);
        }
        assert_eq!(all_jobs(&dirs).len(), crate::catalog::bundled().entries.len());
    }

    #[test]
    fn start_goes_on_with_queued_and_interrupted_entries_not_only_the_list() {
        if !have_tools() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(&t.path().join("home"));
        dirs.ensure().unwrap();
        let data = vec![5u8; 40_000];
        let src = t.path().join("q.img");
        fs::write(&src, &data).unwrap();
        let sha = sha_of(&data);
        let en = |id: &str| entry(id, format!("file://{}", src.display()), &format!("{id}.img"), 40_000, &sha, None);
        // one queued with nobody to do it, one interrupted: "start" must take both
        for (n, (id, state)) in [("q1", "queued"), ("q2", "interrupted")].into_iter().enumerate() {
            write_job(&dirs, &JobFile { entry: en(id), state: state.into(), order: n as u64, received: 0, speed: 0, error: String::new(), note: String::new(), updated: 1.0 }).unwrap();
        }
        let d = client(&dirs);
        assert_eq!(d.start_list(), 2);
        assert_eq!(wait(&d, "q1").state, State::Done);
        assert_eq!(wait(&d, "q2").state, State::Done);
        assert_eq!(d.start_list(), 0, "nothing left to start");
    }

    #[test]
    fn the_journal_keeps_itself_small() {
        let t = tempfile::tempdir().unwrap();
        let dirs = UserDirs::new(&t.path().join("home"));
        for i in 0..4000 {
            log(&dirs, &format!("line number {i} with some padding to make it longer ........................"));
        }
        let size = fs::metadata(jobs_dir(&dirs).join("worker.log")).unwrap().len();
        assert!(size < 80 * 1024, "{size} bytes");
        assert!(fs::read_to_string(jobs_dir(&dirs).join("worker.log")).unwrap().contains("line number 3999"));
    }
}
