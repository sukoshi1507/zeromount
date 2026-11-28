// SPDX-License-Identifier: MIT
//! Renders the demo's fractal alone to a PPM file: `cargo run --example fractal -- out.ppm T CELL`.
use zeromount_ui::{demo, Canvas};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let t: f32 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(3.0);
    let cell: i32 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(2);
    let mut c = Canvas::new(320, 170, 0);
    demo::fractal(&mut c, t, 0.6, 0.0, cell, 1.0);
    let mut out = format!("P6\n320 170\n255\n").into_bytes();
    for y in 0..170 {
        for x in 0..320 {
            let p = c.get(x, y).unwrap();
            out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
        }
    }
    std::fs::write(&a[1], out).unwrap();
}
