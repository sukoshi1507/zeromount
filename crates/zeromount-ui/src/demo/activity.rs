// SPDX-License-Identifier: MIT
//! The "disk activity" page: an oscilloscope on how fast the computer is reading the presented image. The trace is the
//! read speed from the SD card over the last seconds (see zeromount-core's `activity`), drawn with the oscilloscope
//! trace of zerostack-cardputer3d. Nothing is simulated: a flat line means the computer is not reading.

use super::live::header;
use super::*;
use zerostack_cardputer3d::demo::scope::waveform;

#[derive(Clone, Debug, Default)]
pub struct ActivityView {
    pub title: String,
    pub name: String,
    pub detail: String,
    pub state_label: String,
    pub state_color: Rgb,
    /// What the page shows, e.g. "Reads by the computer".
    pub heading: String,
    /// The read speeds, oldest first, in the unit of `max` (MB/s). Empty when the device has no statistics.
    pub history: Vec<f32>,
    /// The top of the scale.
    pub max: f32,
    /// "12.4 MB/s" and "max 20 MB/s".
    pub rate_label: String,
    pub max_label: String,
    /// Why there is no trace (shown in the middle of the empty scope).
    pub note: String,
    pub keys: String,
    /// False when there is nothing to draw: the scope stays empty and the note says why.
    pub available: bool,
    /// The timer, as in the live page.
    pub timer: Option<(String, f32)>,
}

pub fn render(c: &mut Canvas, f: &Fonts, v: &ActivityView) {
    for y in 0..SCREEN_H {
        c.fill_rect(0, y, SCREEN_W, 1, mix(0x070b12, 0x03050a, y as f32 / SCREEN_H as f32));
    }
    header(c, f, &v.title, &v.name, &v.detail, &v.state_label, v.state_color);

    // The scope: a graticule, the trace and its glow.
    let (x, y, w, h) = (8, 47, 304, 76);
    c.fill_rect(x - 1, y - 1, w + 2, h + 2, 0x1c3a44);
    c.fill_rect(x, y, w, h, 0x04070c);
    for k in 1..8 {
        c.fill_rect(x + k * (w - 1) / 8, y, 1, h, 0x0e1c24);
    }
    for k in 1..4 {
        c.fill_rect(x, y + k * (h - 1) / 4, w, 1, 0x0e1c24);
    }
    if v.available && !v.history.is_empty() {
        // 0 is the bottom of the scope and the top of the scale is the top: map to the full range of a waveform.
        let max = v.max.max(0.001);
        let samples: Vec<i16> = v.history.iter().map(|s| ((s / max).clamp(0.0, 1.0) * 65534.0 - 32767.0) as i16).collect();
        let hue = 0.40;
        waveform(c, &samples, x, y + 1, w, h - 2, mix(hsv(hue, 0.6, 1.0), 0x000000, 0.65)); // glow, a pixel below and dim
        waveform(c, &samples, x, y - 1, w, h - 2, hsv(hue, 0.5, 1.0));
        // The newest sample as a bright dot at the right edge.
        let last = samples[samples.len() - 1] as f32;
        let ly = y + h / 2 - 1 - (last / 32768.0 * (h as f32 / 2.0 - 1.0)) as i32;
        c.fill_rect(x + w - 3, ly - 1, 3, 3, 0xffffff);
    }
    // Scale and readout.
    f.draw(c, "0", x + 3, y + h - 12, 8, false, 0x4a6a74);
    if v.available {
        let mw = f.width(&v.max_label, 8, false);
        f.draw(c, &v.max_label, x + w - mw - 4, y + 3, 8, false, 0x4a6a74);
        f.draw(c, &v.rate_label, x + 6, y + 3, 14, true, 0xe9fff4);
    }
    f.draw(c, &v.heading, x, y + h + 6, 9, true, 0x8896ad);
    if !v.available {
        // Say why the scope is empty, in the middle of it.
        let note = f.clip(&v.note, 9, false, w - 16);
        let nw = f.width(&note, 9, false);
        f.draw(c, &note, x + (w - nw) / 2, y + h / 2 - 5, 9, false, 0x8896ad);
    }

    if let Some((label, left)) = &v.timer {
        c.fill_rect(0, SCREEN_H - 30, SCREEN_W, 17, 0x05060c);
        f.draw(c, label, 6, SCREEN_H - 29, 9, true, 0x3d9bff);
        c.fill_rect(6, SCREEN_H - 16, SCREEN_W - 12, 3, 0x1c2433);
        c.fill_rect(6, SCREEN_H - 16, ((SCREEN_W - 12) as f32 * left.clamp(0.0, 1.0)) as i32, 3, 0x3d9bff);
    }
    c.fill_rect(0, SCREEN_H - 13, SCREEN_W, 13, 0x05060c);
    f.draw(c, &v.keys, 4, SCREEN_H - 12, 9, false, 0x8896ad);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Lang;

    fn view(history: Vec<f32>, available: bool) -> ActivityView {
        ActivityView {
            title: "DISK ACTIVITY".into(),
            name: "omarchy-4.5.0-x86.iso".into(),
            detail: "USB disk · read-only".into(),
            state_label: "Connected to computer".into(),
            state_color: 0x7fd48a,
            heading: "Reads by the computer".into(),
            history,
            max: 20.0,
            rate_label: "12.4 MB/s".into(),
            max_label: "max 20 MB/s".into(),
            note: "Read speed of the image from the SD card, last 37 s".into(),
            keys: "U unmount  T view  H help  Esc back".into(),
            available,
            timer: Some(("unmounts in 50 min".into(), 0.8)),
        }
    }

    fn render_to(v: &ActivityView) -> Option<Canvas> {
        let f = Fonts::load(Lang::En).ok()?;
        let mut c = Canvas::new(SCREEN_W, SCREEN_H, 0);
        render(&mut c, &f, v);
        Some(c)
    }

    fn lit_in_scope(c: &Canvas) -> usize {
        let lum = |p: u32| ((p >> 16) & 0xFF) + ((p >> 8) & 0xFF) + (p & 0xFF);
        (47..123).flat_map(|y| (8..312).map(move |x| (x, y))).filter(|(x, y)| lum(c.get(*x, *y).unwrap()) > 300).count()
    }

    #[test]
    fn a_busy_history_draws_a_trace_and_a_flat_one_stays_at_the_bottom() {
        let busy: Vec<f32> = (0..150).map(|i| 8.0 + 8.0 * ((i as f32) * 0.3).sin()).collect();
        let Some(a) = render_to(&view(busy, true)) else { return };
        let Some(b) = render_to(&view(vec![0.0; 150], true)) else { return };
        assert!(lit_in_scope(&a) > 400, "a busy trace is visible ({})", lit_in_scope(&a));
        // A flat zero trace lies along the bottom edge of the scope, so nothing bright sits in the middle rows.
        let middle: usize = (70..100).flat_map(|y| (8..312).map(move |x| (x, y))).filter(|(x, y)| {
            let p = b.get(*x, *y).unwrap();
            ((p >> 16) & 0xFF) + ((p >> 8) & 0xFF) + (p & 0xFF) > 300
        }).count();
        assert!(middle < 30, "a flat trace does not climb ({middle})");
    }

    #[test]
    fn without_statistics_the_scope_is_empty_and_the_note_says_why() {
        let mut v = view(vec![], false);
        v.note = "Activity is not available for this drive".into();
        let Some(c) = render_to(&v) else { return };
        // The trace is the bright green of the scope; the grey note and the grid are not.
        let trace = (47..123).flat_map(|y| (8..312).map(move |x| (x, y))).filter(|(x, y)| (c.get(*x, *y).unwrap() >> 8) & 0xFF > 0xd0).count();
        assert_eq!(trace, 0, "no trace is drawn");
        assert!(lit_in_scope(&c) > 20, "but the note is there");
    }

    #[test]
    fn it_is_fast_enough_for_a_small_cpu() {
        let Ok(f) = Fonts::load(Lang::En) else { return };
        let v = view((0..150).map(|i| (i % 20) as f32).collect(), true);
        let mut c = Canvas::new(SCREEN_W, SCREEN_H, 0);
        let start = std::time::Instant::now();
        for _ in 0..60 {
            render(&mut c, &f, &v);
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0 / 60.0;
        assert!(ms < 40.0, "{ms:.1} ms per frame on this machine");
    }
}
