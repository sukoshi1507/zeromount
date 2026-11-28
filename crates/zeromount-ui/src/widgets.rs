// SPDX-License-Identifier: MIT
//! Building blocks shared by the screens: frame, title bar, footer, text helpers.

use crate::canvas::{Canvas, Rgb};
use crate::font::Fonts;
use crate::style::*;
use crate::{SCREEN_H, SCREEN_W};

pub struct Painter<'a> {
    pub canvas: &'a mut Canvas,
    pub fonts: &'a Fonts,
}

impl Painter<'_> {
    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        self.canvas.fill_rect(x, y, w, h, c);
    }

    /// One line, cut with "..." when `max_w` is given and the text is longer.
    pub fn text(&mut self, s: &str, px: u32, bold: bool, color: Rgb, x: i32, y: i32, max_w: Option<i32>) {
        match max_w {
            Some(w) => {
                let clipped = self.fonts.clip(s, px, bold, w);
                self.fonts.draw(self.canvas, &clipped, x, y, px, bold, color);
            }
            None => {
                self.fonts.draw(self.canvas, s, x, y, px, bold, color);
            }
        }
    }

    /// Wrapped text, at most `max_lines` lines; returns the number of lines drawn.
    pub fn paragraph(&mut self, s: &str, px: u32, color: Rgb, x: i32, y: i32, w: i32, max_lines: usize) -> usize {
        let lines = self.fonts.wrap(s, px, false, w);
        let lh = self.fonts.line_height(px, false);
        for (i, l) in lines.iter().take(max_lines).enumerate() {
            self.fonts.draw(self.canvas, l, x, y + i as i32 * lh, px, false, color);
        }
        lines.len().min(max_lines)
    }

    pub fn text_centered_at(&mut self, s: &str, px: u32, bold: bool, color: Rgb, cx: i32, y: i32, max_w: i32) {
        let clipped = self.fonts.clip(s, px, bold, max_w);
        let w = self.fonts.width(&clipped, px, bold);
        self.fonts.draw(self.canvas, &clipped, cx - w / 2, y, px, bold, color);
    }

    pub fn paragraph_centered(&mut self, s: &str, px: u32, color: Rgb, cx: i32, y: i32, w: i32, max_lines: usize) {
        let lines = self.fonts.wrap(s, px, false, w);
        let lh = self.fonts.line_height(px, false);
        for (i, l) in lines.iter().take(max_lines).enumerate() {
            let lw = self.fonts.width(l, px, false);
            self.fonts.draw(self.canvas, l, cx - lw / 2, y + i as i32 * lh, px, false, color);
        }
    }

    pub fn text_right(&mut self, s: &str, px: u32, bold: bool, color: Rgb, right_margin: i32, y: i32) {
        let w = self.fonts.width(s, px, bold);
        self.text(s, px, bold, color, SCREEN_W - right_margin - w, y, None);
    }

    /// 8x7 pointing-right triangle, menu cursor.
    pub fn cursor(&mut self, x: i32, y: i32) {
        self.rect(x, y, 2, 7, ACCENT);
        self.rect(x + 2, y + 1, 2, 5, ACCENT);
        self.rect(x + 4, y + 2, 2, 3, ACCENT);
        self.rect(x + 6, y + 3, 2, 1, ACCENT);
    }

    /// A chunky arrow at the screen edge pointing at the part to operate: `left` or right.
    pub fn arrow(&mut self, left: bool, y: i32, c: Rgb) {
        let (head_w, shaft_w, half_h, shaft_h) = (22, 24, 20, 8);
        let w = head_w + shaft_w;
        let x0 = if left { 6 } else { SCREEN_W - 6 - w };
        for i in 0..head_w {
            let h = half_h * (i + 1) / head_w; // grows away from the tip
            let x = if left { x0 + i } else { x0 + w - 1 - i };
            self.rect(x, y - h, 1, 2 * h + 1, c);
        }
        let sx = if left { x0 + head_w } else { x0 };
        self.rect(sx, y - shaft_h, shaft_w, 2 * shaft_h + 1, c);
    }

    /// Cream outline, accent band, dark line, gold studs.
    pub fn frame(&mut self) {
        let (w, h) = (SCREEN_W, SCREEN_H);
        self.rect(0, 0, w, 1, CREAM);
        self.rect(0, h - 1, w, 1, CREAM);
        self.rect(0, 0, 1, h, CREAM);
        self.rect(w - 1, 0, 1, h, CREAM);
        self.rect(1, 1, w - 2, 2, ACCENT);
        self.rect(1, h - 3, w - 2, 2, ACCENT);
        self.rect(1, 1, 2, h - 2, ACCENT);
        self.rect(w - 3, 1, 2, h - 2, ACCENT);
        self.rect(3, 3, w - 6, 1, BACKGROUND);
        self.rect(3, h - 4, w - 6, 1, BACKGROUND);
        self.rect(3, 3, 1, h - 6, BACKGROUND);
        self.rect(w - 4, 3, 1, h - 6, BACKGROUND);
        for (x, y) in [(0, 0), (w - 2, 0), (0, h - 2), (w - 2, h - 2)] {
            self.rect(x, y, 2, 2, BACKGROUND);
        }
        for (x, y) in [(INSET, INSET), (w - INSET - 2, INSET), (INSET, h - INSET - 2), (w - INSET - 2, h - INSET - 2)] {
            self.rect(x, y, 2, 2, PRIMARY);
        }
    }

    /// Title bar: a status dot, the title, and a short state at the right.
    pub fn bar(&mut self, title: &str, right: &str, right_color: Rgb, dot: Rgb, activity: Option<(&str, f32)>) {
        self.rect(INSET, INSET, INNER_W, BAR_H, SURFACE);
        self.rect(INSET, INSET + BAR_H - 1, INNER_W, 1, ACCENT);
        self.canvas.fill_circle(INSET as f32 + 11.0, INSET as f32 + 8.5, 3.5, dot);
        let rw = self.fonts.width(right, 10, true);
        let room = SCREEN_W - 2 * INSET - 22 - rw - 14;
        let tw = self.fonts.width(title, 12, true).min(room);
        self.text(title, 12, true, TEXT, INSET + 22, INSET + 2, Some(room));
        // A download running in the background: a small gauge and its percentage next to the title.
        if let Some((label, fraction)) = activity {
            let x = INSET + 22 + tw + 8;
            let lw = self.fonts.width(label, 9, true);
            if x + 28 + lw + 4 < SCREEN_W - INSET - rw - 14 {
                self.progress(x, INSET + 7, 24, fraction, PRIMARY);
                self.text(label, 9, true, PRIMARY, x + 28, INSET + 4, None);
            }
        }
        self.text_right(right, 10, true, right_color, INSET + 6, INSET + 3);
    }

    /// Footer: a banner message, or key caps with their labels.
    pub fn footer(&mut self, hints: &[(String, String)], banner: Option<(&str, bool)>) {
        self.rect(INSET, FOOT_TOP, INNER_W, FOOT_H, BAR);
        self.rect(INSET, FOOT_TOP, INNER_W, 1, BORDER);
        if let Some((msg, is_error)) = banner {
            self.text(msg, 10, false, if is_error { ERROR } else { PRIMARY }, INSET + 6, FOOT_TOP + 3, Some(INNER_W - 12));
            return;
        }
        let mut x = INSET + 6;
        for (key, label) in hints {
            let kw = self.fonts.width(key, 9, false) + 8;
            let lw = self.fonts.width(label, 9, false);
            if x + kw + 3 + lw > SCREEN_W - INSET - 4 {
                break;
            }
            self.canvas.bordered(x, FOOT_TOP + 3, kw, 13, SURFACE, 2, CREAM);
            self.text_centered_at(key, 9, false, TEXT, x + kw / 2, FOOT_TOP + 5, kw);
            self.text(label, 9, false, DIM, x + kw + 3, FOOT_TOP + 3, None);
            x += kw + 3 + lw + 7;
        }
    }

    /// A thin progress bar.
    pub fn progress(&mut self, x: i32, y: i32, w: i32, fraction: f32, color: Rgb) {
        self.rect(x, y, w, 4, BORDER);
        let f = ((w as f32) * fraction.clamp(0.0, 1.0)) as i32;
        self.rect(x, y, f, 4, color);
    }
}
