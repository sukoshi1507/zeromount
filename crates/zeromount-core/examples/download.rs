// SPDX-License-Identifier: MIT
//! Downloads catalog entries with the app's own download code, to check downloads on a device.
//!
//!   download <id> [folder] [seconds]      download in this process (the worker runs on a thread) and print what happens
//!   download --start <id> <folder> <exe>  queue it and start the real worker (`<exe> --download-worker`, under systemd
//!                                         --user), then exit at once: like closing the app
//!   download --status <folder>            print the downloads and whether a worker is running
//!
//! The folder defaults to a temporary one; images go in `<folder>/zeromount/images`.

use std::sync::Arc;
use std::time::{Duration, Instant};
use zeromount_core::catalog;
use zeromount_core::download::{run_worker, spawn_worker_exe, worker_running, Downloads, State, WorkerOptions};
use zeromount_core::images::human_size;
use zeromount_core::paths::UserDirs;

fn entry_of(id: &str) -> catalog::Entry {
    catalog::bundled().entries.into_iter().find(|e| e.id == id).unwrap_or_else(|| {
        eprintln!("no such entry: {id}");
        std::process::exit(2)
    })
}

fn print(i: &zeromount_core::download::Info) {
    println!("{}  {:?}  {} of {}  {}/s  {} {}", i.id, i.state, human_size(i.received), human_size(i.total), human_size(i.speed), i.error, i.note);
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(String::as_str) {
        Some("--status") => {
            let dirs = UserDirs::new(std::path::Path::new(a.get(2).expect("a folder")));
            let d = Downloads::with_spawner(dirs.clone(), Arc::new(|_| {}));
            println!("worker running: {}", worker_running(&dirs));
            d.list().iter().for_each(print);
        }
        Some("--start") => {
            let (id, folder, exe) = (a.get(2).expect("an id"), a.get(3).expect("a folder"), a.get(4).expect("the app binary").clone());
            let dirs = UserDirs::new(std::path::Path::new(folder));
            let d = Downloads::with_spawner(dirs, Arc::new(move |dirs| spawn_worker_exe(std::path::Path::new(&exe), dirs)));
            match d.start(&entry_of(id)) {
                Ok(()) => println!("queued {id}; the worker was started and this process is exiting"),
                Err(e) => println!("refused: {e}"),
            }
        }
        Some(id) => {
            let base = a.get(2).map(std::path::PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("zm-dl-test"));
            let dirs = UserDirs::new(&base);
            let entry = entry_of(id);
            println!("{} ({}), into {}", entry.name, human_size(entry.size), dirs.images().display());
            let d = Downloads::with_spawner(dirs.clone(), Arc::new(|d: &UserDirs| {
                let d = d.clone();
                std::thread::spawn(move || run_worker(&d, WorkerOptions::default()));
            }));
            if let Err(e) = d.start(&entry) {
                println!("start refused: {e}");
                std::process::exit(1);
            }
            let started = Instant::now();
            let limit = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(120);
            let mut last = (State::Queued, String::new(), 0u64);
            loop {
                std::thread::sleep(Duration::from_millis(1000));
                let Some(i) = d.list().into_iter().find(|i| i.id == entry.id) else {
                    println!("the download vanished from the list");
                    std::process::exit(1)
                };
                let line = (i.state, i.error.clone(), i.received);
                if line != last {
                    print!("{:>5.1}s  ", started.elapsed().as_secs_f32());
                    print(&i);
                    last = line;
                }
                match i.state {
                    State::Done => return println!("done in {:.1}s", started.elapsed().as_secs_f32()),
                    State::Error | State::Interrupted => {
                        println!("FAILED: {}", i.error);
                        std::process::exit(1);
                    }
                    _ => {}
                }
                if started.elapsed() > Duration::from_secs(limit) {
                    println!("still running after the time limit; cancelling");
                    d.cancel(&entry.id);
                    return;
                }
            }
        }
        None => eprintln!("usage: download <id> [folder] [seconds] | --start <id> <folder> <exe> | --status <folder>"),
    }
}
