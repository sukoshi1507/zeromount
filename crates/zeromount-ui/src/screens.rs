// SPDX-License-Identifier: MIT
//! Draws a `View`: the app builds the data of a screen, this module only paints it.

use crate::canvas::{Canvas, Rgb};
use crate::font::Fonts;
use crate::style::*;
use crate::widgets::Painter;
use crate::{SCREEN_H, SCREEN_W};

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub label: String,
    pub value: String,
    /// Colour of the value; dim when absent.
    pub color: Option<Rgb>,
    /// Shows a progress bar under the label.
    pub progress: Option<f32>,
}

impl Row {
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Row { label: label.into(), value: value.into(), color: None, progress: None }
    }
    pub fn colored(mut self, c: Rgb) -> Self {
        self.color = Some(c);
        self
    }
}

#[derive(Clone, Debug)]
pub struct Para {
    pub text: String,
    pub px: u32,
    pub color: Rgb,
    pub bold: bool,
    pub center: bool,
    pub max_lines: usize,
}

impl Para {
    pub fn new(text: impl Into<String>, px: u32, color: Rgb) -> Self {
        Para { text: text.into(), px, color, bold: false, center: false, max_lines: 6 }
    }
    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }
    pub fn center(mut self) -> Self {
        self.center = true;
        self
    }
    pub fn lines(mut self, n: usize) -> Self {
        self.max_lines = n;
        self
    }
}

/// The box at the top of the home screen.
#[derive(Clone, Debug)]
pub struct HomeBanner {
    pub mounted: bool,
    /// "● MOUNTED · 59m left"
    pub tag: String,
    pub right: String,
    pub right_color: Rgb,
    /// The mounted image's name, or the hint when nothing is mounted.
    pub name: String,
    /// Shown instead of the hint when set (e.g. the switch warning).
    pub warning: Option<String>,
}

#[derive(Clone, Debug)]
pub struct StatusBody {
    pub name: String,
    pub sub: String,
    pub headline: String,
    pub headline_color: Rgb,
    pub text: String,
    /// A flashing arrow at the edge: true for the left side.
    pub arrow_left: Option<bool>,
    /// Shown at the bottom right, e.g. "unmounts in 59m".
    pub note: Option<(String, Rgb)>,
}

#[derive(Clone, Debug)]
pub enum Body {
    List { rows: Vec<Row>, selected: usize, empty: String },
    Home { banner: HomeBanner, rows: Vec<Row>, selected: usize },
    Status(StatusBody),
    Text(Vec<Para>),
    /// The full-screen demo: it paints everything itself (no frame, bar or footer).
    Demo(Box<crate::demo::DemoView>),
    /// The "USB drive" page while an image is presented: also painted entirely by itself.
    Live(Box<crate::demo::live::LiveView>),
    /// The "disk activity" oscilloscope page.
    Activity(Box<crate::demo::activity::ActivityView>),
    /// A question or password prompt. `input` is the number of typed characters, masked.
    Dialog { title: String, message: String, input: Option<usize>, status: Option<(String, Rgb)> },
}

#[derive(Clone, Debug)]
pub struct View {
    pub title: String,
    pub right: String,
    pub right_color: Rgb,
    pub dot: Rgb,
    pub hints: Vec<(String, String)>,
    pub banner: Option<(String, bool)>,
    pub body: Body,
    /// Some(seconds): draws the animated raster band (copper bars and a scroller) above a list.
    pub raster: Option<f32>,
    /// A download running in the background: label and fraction, shown next to the title.
    pub activity: Option<(String, f32)>,
}

fn draw_rows(p: &mut Painter, rows: &[Row], selected: usize, top_y: i32, bottom_y: i32) {
    let visible = ((bottom_y - top_y) / ROW_H).max(1) as usize;
    let first = if selected < visible { 0 } else { selected + 1 - visible };
    for (i, row) in rows.iter().enumerate().skip(first).take(visible) {
        let y = top_y + (i - first) as i32 * ROW_H;
        let is_sel = i == selected;
        if is_sel {
            p.rect(INSET + 2, y, INNER_W - 4, ROW_H - 1, SELECTED_ROW);
            p.cursor(INSET + 5, y + 5);
        }
        let vw = if row.value.is_empty() { 0 } else { p.fonts.width(&row.value, 10, false).min(INNER_W / 2) + 6 };
        let label_y = if row.progress.is_some() { y + 1 } else { y + 2 };
        p.text(&row.label, 11, is_sel, if is_sel { TEXT } else { CREAM }, INSET + 18, label_y, Some(INNER_W - 26 - vw));
        if !row.value.is_empty() {
            p.text(&row.value, 10, false, row.color.unwrap_or(DIM), SCREEN_W - INSET - 6 - vw + 6, y + 3, Some(INNER_W / 2));
        }
        if let Some(f) = row.progress {
            p.progress(INSET + 18, y + 13, INNER_W - 30, f, ACCENT);
        }
    }
    // A thin scroll indicator when the list does not fit.
    if rows.len() > visible {
        let track = bottom_y - top_y;
        let h = (track * visible as i32 / rows.len() as i32).max(6);
        let y = top_y + (track - h) * first as i32 / (rows.len() - visible).max(1) as i32;
        p.rect(SCREEN_W - INSET - 3, y, 2, h, BORDER);
    }
}

fn draw_home_banner(p: &mut Painter, b: &HomeBanner) {
    let (x, y, w, h) = (INSET + 2, CONTENT_TOP + 3, INNER_W - 4, 36);
    p.canvas.bordered(x, y, w, h, SURFACE, 1, if b.mounted { OK } else if b.warning.is_some() { WARN } else { BORDER });
    if b.mounted {
        // The connection state takes what it needs at the right; the tag gets the rest.
        let rw = p.fonts.width(&b.right, 9, false).min(w / 2);
        p.text(&b.tag, 10, true, OK, x + 6, y + 3, Some(w - 18 - rw));
        p.text(&b.right, 9, false, b.right_color, x + w - 6 - rw, y + 4, Some(w / 2));
        p.text(&b.name, 12, true, TEXT, x + 6, y + 17, Some(w - 12));
    } else if let Some(warn) = &b.warning {
        p.text(&b.name, 10, true, DIM, x + 6, y + 3, Some(w - 12));
        p.paragraph(warn, 10, WARN, x + 6, y + 16, w - 12, 2);
    } else {
        p.text(&b.tag, 11, true, DIM, x + 6, y + 3, Some(w - 12));
        p.paragraph(&b.name, 10, DIM, x + 6, y + 18, w - 12, 1);
    }
}

fn draw_status(p: &mut Painter, s: &StatusBody) {
    let cx = SCREEN_W / 2;
    p.text_centered_at(&s.name, 12, true, TEXT, cx, CONTENT_TOP + 4, SCREEN_W - 24);
    p.text_centered_at(&s.sub, 10, false, DIM, cx, CONTENT_TOP + 20, SCREEN_W - 24);
    let top = CONTENT_TOP + 44;
    // With an arrow the text moves to the free side so the arrow never covers it.
    let (tx, tw) = match s.arrow_left {
        Some(true) => (190, 190),
        Some(false) => (130, 190),
        None => (cx, 270),
    };
    p.text_centered_at(&s.headline, 12, true, s.headline_color, tx, top, tw);
    p.paragraph_centered(&s.text, 10, DIM, tx, top + 20, tw, 4);
    if let Some(left) = s.arrow_left {
        p.arrow(left, CONTENT_TOP + 66, ACCENT);
    }
    if let Some((note, c)) = &s.note {
        p.text_right(note, 9, false, *c, INSET + 4, FOOT_TOP - 12);
    }
}

fn draw_text(p: &mut Painter, paras: &[Para]) {
    let mut y = CONTENT_TOP + 5;
    for para in paras {
        let lh = p.fonts.line_height(para.px, para.bold);
        let lines = p.fonts.wrap(&para.text, para.px, para.bold, INNER_W - 16);
        for l in lines.iter().take(para.max_lines) {
            if y + lh > FOOT_TOP {
                return;
            }
            if para.center {
                let w = p.fonts.width(l, para.px, para.bold);
                p.fonts.draw(p.canvas, l, SCREEN_W / 2 - w / 2, y, para.px, para.bold, para.color);
            } else {
                p.fonts.draw(p.canvas, l, INSET + 8, y, para.px, para.bold, para.color);
            }
            y += lh;
        }
        y += 3;
    }
}

fn draw_dialog(p: &mut Painter, title: &str, message: &str, input: Option<usize>, status: &Option<(String, Rgb)>) {
    p.text(title, 12, true, TEXT, INSET + 8, CONTENT_TOP + 5, Some(INNER_W - 16));
    let lines = p.paragraph(message, 10, DIM, INSET + 8, CONTENT_TOP + 24, INNER_W - 16, 4);
    let mut y = CONTENT_TOP + 24 + lines as i32 * 13 + 5;
    if let Some(n) = input {
        p.canvas.bordered(INSET + 8, y, INNER_W - 16, 18, BAR, 1, ACCENT);
        let dots = "•".repeat(n.min(32));
        p.text(&dots, 12, false, TEXT, INSET + 13, y + 1, Some(INNER_W - 26));
        y += 22;
    }
    if let Some((s, c)) = status {
        p.text(s, 10, true, *c, INSET + 8, y.min(FOOT_TOP - 14), Some(INNER_W - 16));
    }
}

const BAND_H: i32 = 16;
const SCROLLER: &str = "ZEROMOUNT PRESENTS  ///  DOWNLOADING ... PLEASE STAND BY  ///  GREETINGS TO ALL THE SCENERS  ///  ";

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xFF) as f32, ((b >> s) & 0xFF) as f32);
        ((x + (y - x) * t.clamp(0.0, 1.0)) as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

/// Copper bars bouncing behind a right-to-left scroller, in the colours of the old cracktros.
fn draw_raster(p: &mut Painter, phase: f32) {
    let (x, y, w, h) = (INSET + 2, CONTENT_TOP + 2, INNER_W - 4, BAND_H);
    let mut band = Canvas::new(w, h, 0x1c0000);
    const BARS: [Rgb; 3] = [0xff2a2a, 0xffa020, 0xfff0b0];
    for dy in 0..h {
        let mut c: Rgb = 0x1c0000;
        for (k, col) in BARS.iter().enumerate() {
            let centre = h as f32 / 2.0 + (phase * 2.2 + k as f32 * 2.1).sin() * (h as f32 / 2.0 - 3.0);
            let d = (dy as f32 + 0.5 - centre).abs();
            c = mix(c, *col, (1.0 - d / 4.0).max(0.0));
        }
        band.fill_rect(0, dy, w, 1, c);
    }
    let text_w = p.fonts.width(SCROLLER, 11, true);
    let x0 = w - ((phase * 55.0) as i32 % (text_w + w));
    for (dx, dy, col) in [(1, 1, 0x000000), (0, 0, 0xffffff)] {
        p.fonts.draw(&mut band, SCROLLER, x0 + dx, 1 + dy, 11, true, col);
    }
    for yy in 0..h {
        for xx in 0..w {
            if let Some(c) = band.get(xx, yy) {
                p.canvas.set(x + xx, y + yy, c);
            }
        }
    }
}

pub fn render(canvas: &mut Canvas, fonts: &Fonts, v: &View) {
    if let Body::Demo(d) = &v.body {
        crate::demo::render(canvas, fonts, d);
        return;
    }
    if let Body::Live(l) = &v.body {
        crate::demo::live::render(canvas, fonts, l);
        return;
    }
    if let Body::Activity(a) = &v.body {
        crate::demo::activity::render(canvas, fonts, a);
        return;
    }
    canvas.fill_rect(0, 0, SCREEN_W, SCREEN_H, BACKGROUND);
    let mut p = Painter { canvas, fonts };
    p.frame();
    p.bar(&v.title, &v.right, v.right_color, v.dot, v.activity.as_ref().map(|(l, f)| (l.as_str(), *f)));
    match &v.body {
        Body::List { rows, selected, empty } => {
            let top = match v.raster {
                Some(phase) => {
                    draw_raster(&mut p, phase);
                    CONTENT_TOP + 2 + BAND_H + 2
                }
                None => CONTENT_TOP + 2,
            };
            if rows.is_empty() {
                p.paragraph(empty, 10, DIM, INSET + 10, top + 8, INNER_W - 20, 6);
            } else {
                draw_rows(&mut p, rows, *selected, top, FOOT_TOP - 2);
            }
        }
        Body::Home { banner, rows, selected } => {
            draw_home_banner(&mut p, banner);
            draw_rows(&mut p, rows, *selected, CONTENT_TOP + 42, FOOT_TOP - 1);
        }
        Body::Status(s) => draw_status(&mut p, s),
        Body::Text(paras) => draw_text(&mut p, paras),
        Body::Demo(_) | Body::Live(_) | Body::Activity(_) => {}
        Body::Dialog { title, message, input, status } => draw_dialog(&mut p, title, message, *input, status),
    }
    p.footer(&v.hints, v.banner.as_ref().map(|(m, e)| (m.as_str(), *e)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fonts() -> Option<Fonts> {
        Fonts::load(crate::Lang::En).ok() // skipped on a machine without Noto CJK
    }

    fn sample(body: Body) -> View {
        View { title: "ZeroMount".into(), right: "14.2 GB free".into(), right_color: DIM, dot: OK, hints: vec![("Enter".into(), "select".into())], banner: None, body, raster: Some(1.3), activity: Some(("42%".into(), 0.42)) }
    }

    #[test]
    fn every_body_renders_without_panicking_and_paints_the_frame() {
        let Some(f) = fonts() else { return };
        let bodies = vec![
            Body::List { rows: (0..30).map(|i| Row::new(format!("Row {i}"), "v")).collect(), selected: 25, empty: String::new() },
            Body::List { rows: vec![], selected: 0, empty: "Nothing here".into() },
            Body::Home {
                banner: HomeBanner { mounted: true, tag: "● MOUNTED".into(), right: "Connected".into(), right_color: OK, name: "omarchy.iso".into(), warning: None },
                rows: vec![Row::new("A", ""), Row::new("B", "3")],
                selected: 1,
            },
            Body::Status(StatusBody { name: "x.iso".into(), sub: "USB disk".into(), headline: "Flip".into(), headline_color: ACCENT, text: "Long text ".repeat(20), arrow_left: Some(true), note: Some(("unmounts in 5m".into(), ACCENT)) }),
            Body::Text(vec![Para::new("hello ".repeat(80), 10, DIM)]),
            Body::Dialog { title: "Password".into(), message: "msg".into(), input: Some(40), status: Some(("Wrong".into(), ERROR)) },
        ];
        for b in bodies {
            let mut c = Canvas::new(SCREEN_W, SCREEN_H, 0);
            render(&mut c, &f, &sample(b));
            assert_eq!(c.get(0, 0), Some(BACKGROUND)); // rounded corner
            assert_eq!(c.get(SCREEN_W / 2, 0), Some(CREAM)); // frame
        }
    }
}
