// SPDX-License-Identifier: MIT
//! ZeroMount for the CardputerZero: present disk images over USB.
//!
//!   zeromount [--sudo sudo] [--png OUT.png] [--demo SCENE] [--lang fr|en] [--music-wav OUT.wav] [--bench]
//!   zeromount --download-worker [--root DIR]    (what the app starts to download in the background)
//!
//! `--png` renders the first frame to a file and exits (no display, no keyboard); `--demo` fills the app with
//! sample data (scenes: home mounted switch plug idle connected warning images options categories catalog detail
//! settings help password confirm), to check the screens on a machine without the device.

mod app;
mod fb;
mod music;

use app::App;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use zeromount_core::input::{KeyRouter, Keypad, Routed};
use zeromount_core::paths::{Sys, UserDirs};
use zeromount_ui::{screens, Canvas, Fonts, Lang, SCREEN_H, SCREEN_W};

fn arg_value(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn fail(msg: &str) -> ! {
    eprintln!("zeromount: {msg}");
    std::process::exit(1)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/tmp".into()));
    // The download worker: the app starts its own binary this way (under a transient user unit of systemd) so that the
    // downloads go on when the app is closed. No screen, no keyboard.
    if args.iter().any(|a| a == "--download-worker") {
        let root = arg_value(&args, "--root").map(PathBuf::from).unwrap_or_else(|| UserDirs::new(&home).root);
        zeromount_core::download::run_worker(&UserDirs { root }, Default::default());
        return;
    }
    let lang = arg_value(&args, "--lang").map(|l| Lang::from_code(&l));
    let demo = arg_value(&args, "--demo");
    let dirs = if demo.is_some() { UserDirs::new(&std::env::temp_dir().join("zeromount-demo")) } else { UserDirs::new(&home) };
    if let Some(out) = arg_value(&args, "--music-wav") {
        // Writes the Downloads chiptune as a WAV file, to listen to it without the app.
        let track = if arg_value(&args, "--track").as_deref() == Some("demo") { music::Track::Demo } else { music::Track::Downloads };
        std::fs::write(&out, music::wav(&music::render(track))).unwrap_or_else(|e| fail(&e.to_string()));
        return;
    }
    // `--sudo sudo`: the launcher names the command used to get root, which is also how the OS learns from the
    // `Exec` line that this app asks for root and must run outside its per-app sandbox.
    let sudo = arg_value(&args, "--sudo");
    let mut app = App::new(dirs, Sys::default(), lang, sudo.as_deref());
    if let Some(scene) = &demo {
        app.demo(scene);
        if let Some(t) = arg_value(&args, "--t").and_then(|s| s.parse().ok()) {
            app.set_demo_time(t);
        }
    }
    let mut fonts = Fonts::load(app.lang).unwrap_or_else(|e| fail(&e));
    let mut canvas = Canvas::new(SCREEN_W, SCREEN_H, 0);
    let now = Instant::now();
    app.tick(now);

    if args.iter().any(|a| a == "--bench") {
        // Renders the "How to connect" demo over its whole length and the live "USB drive" page in each state, and
        // reports the cost of a frame (budget: 40 ms at 25 frames a second, 80 ms for the live page at 12).
        let mut measure = |label: &str, scene: &str, frames: usize, set_time: bool| {
            app.demo(scene);
            let (mut total, mut worst) = (0.0f64, 0.0f64);
            for i in 0..frames {
                if set_time {
                    app.set_demo_time(i as f32 * zeromount_ui::demo::LENGTH / frames as f32);
                }
                let start = Instant::now();
                let view = app.view(start);
                screens::render(&mut canvas, &fonts, &view);
                let _ = canvas.to_rgb565();
                let ms = start.elapsed().as_secs_f64() * 1000.0;
                total += ms;
                worst = worst.max(ms);
            }
            println!("{label}: {:.1} ms per frame on average, {:.1} ms worst ({frames} frames)", total / frames as f64, worst);
        };
        measure("how to connect", "howto", 240, true);
        for scene in ["plug", "connected", "idle", "ejected", "scope"] {
            measure(&format!("usb drive ({scene})"), scene, 120, false);
        }
        return;
    }

    if let Some(out) = arg_value(&args, "--png") {
        screens::render(&mut canvas, &fonts, &app.view(now));
        if let Err(e) = zeromount_core::screenshot::write_png(Path::new(&out), &canvas.to_rgba(), SCREEN_W as u32, SCREEN_H as u32) {
            fail(&e);
        }
        return;
    }

    let framebuffer = fb::Framebuffer::open(SCREEN_W as usize, SCREEN_H as usize).unwrap_or_else(|e| fail(&e));
    let mut keypads = Keypad::discover();
    if keypads.is_empty() {
        eprintln!("zeromount: no keyboard found in /dev/input (the screen still works)");
    }
    let mut router = KeyRouter::default();
    while !app.want_quit {
        let now = Instant::now();
        for kp in &mut keypads {
            for ev in kp.poll() {
                for r in router.on_event(ev, now) {
                    if let Routed::Down(key) = r {
                        app.on_key(key, now);
                    }
                }
            }
        }
        app.tick(now);
        if !fonts.serves(app.lang) {
            if let Ok(f) = Fonts::load(app.lang) {
                fonts = f;
            }
        }
        if app.take_dirty() {
            screens::render(&mut canvas, &fonts, &app.view(now));
            if let Err(e) = framebuffer.present(&canvas) {
                eprintln!("zeromount: framebuffer: {e}");
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    app.shutdown();
}
