// SPDX-License-Identifier: MIT
//! The "USB drive" page while an image is presented, in the same demoscene style as the "How to connect" demo and
//! with the same 3D engine: the unit on the left, a computer on the right and the cable between them, acted out
//! differently for each state the USB controller can report. Nothing here is read from the computer: it only knows
//! what the controller says (not attached, configured, suspended, ejected by the host).

use super::*;
use zerostack_cardputer3d::props::monitor;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LiveState {
    /// No computer on the other end: the plug waits, the monitor has no signal.
    #[default]
    NotPlugged,
    /// A computer is talking to us: data flows along the cable and the drive shows up on the monitor.
    Connected,
    /// The computer is off or asleep.
    Idle,
    /// The computer ejected the drive: it is safe to unmount.
    Ejected,
}

#[derive(Clone, Debug, Default)]
pub struct LiveView {
    pub t: f32,
    pub state: LiveState,
    /// "USB drive"
    pub title: String,
    /// The mounted image, or the files drive.
    pub name: String,
    /// "USB disk · read-only"
    pub detail: String,
    /// "Connected to computer"
    pub state_label: String,
    /// What the monitor says, big and small.
    pub screen_title: String,
    pub screen_sub: String,
    /// The auto-unmount countdown: its label and the fraction of time left (1 down to 0).
    pub timer: Option<(String, f32)>,
    pub keys: String,
}

/// A point on a quadratic curve.
fn bezier(a: V3, b: V3, c: V3, u: f32) -> V3 {
    let (p, q) = (a.scale((1.0 - u) * (1.0 - u)), b.scale(2.0 * (1.0 - u) * u));
    p.add(q).add(c.scale(u * u))
}

/// The band at the top of the "USB drive" pages: what is mounted, its mode, and the state of the connection.
pub(super) fn header(c: &mut Canvas, f: &Fonts, title: &str, name: &str, detail: &str, state_label: &str, state_col: Rgb) {
    for y in 0..40 {
        for x in 0..SCREEN_W {
            if let Some(p) = c.get(x, y) {
                c.set(x, y, mix(p, 0x05060c, 0.78));
            }
        }
    }
    c.fill_rect(0, 40, SCREEN_W, 1, mix(state_col, 0x000000, 0.4));
    f.draw(c, title, 6, 3, 9, true, 0x8896ad);
    let label_w = f.width(state_label, 10, true);
    f.draw(c, state_label, SCREEN_W - label_w - 6, 3, 10, true, state_col);
    let name = f.clip(name, 12, true, SCREEN_W - 12);
    f.draw(c, &name, 6, 13, 12, true, 0xffffff);
    f.draw(c, &f.clip(detail, 9, false, SCREEN_W - 12), 6, 28, 9, false, 0x8896ad);
}

pub fn render(c: &mut Canvas, f: &Fonts, v: &LiveView) {
    let t = v.t;
    let (hue, led, state_col) = match v.state {
        LiveState::NotPlugged => (0.07, if (t * 2.5).fract() < 0.5 { 0xffb02e } else { 0x6b4a10 }, 0xff8a4d),
        LiveState::Connected => (0.36, if (t * 4.0).sin() > 0.0 { 0x7fffa0 } else { 0x2a9d4a }, 0x7fd48a),
        LiveState::Idle => (0.60, 0x2a3f66, 0x7fa8ff),
        LiveState::Ejected => (0.48, 0x3de8c8, 0x3de8c8),
    };
    background(c, t, hue, 0.0);

    let cam = Camera { yaw: -0.12, pitch: -0.52, pivot: v3(0.05, 0.0, 0.0), dist: 6.0, focal: 180.0, cx: 160.0, cy: 112.0 };
    let mut s = Scene::new(cam);
    let dev = Xf::at(v3(-2.15, 0.0, 0.0));
    device_top(&mut s, &dev, led);

    // The computer: a monitor on its stand.
    let mon = Xf::at(v3(2.3, 0.0, 0.0));
    let screen_col = match v.state {
        LiveState::Connected => 0x14304d,
        LiveState::Idle => 0x07090d,
        LiveState::Ejected => 0x0b3a30,
        LiveState::NotPlugged => 0x050608,
    };
    monitor(&mut s, &mon, screen_col);

    // The plug and the cable. Unplugged, the plug hovers at the port, bobbing; plugged, it sits in it.
    let port_x = -2.15 + 1.75;
    let plugged = v.state != LiveState::NotPlugged;
    let off = if plugged { 0.02 } else { 0.85 + (t * 3.0).sin() * 0.08 };
    let id = Xf::at(V3::default());
    s.bias = 3.0;
    s.cuboid(v3(port_x + off + 0.24, 0.0, -0.78), v3(0.48, 0.14, 0.34), SILVER, &id);
    s.cuboid(v3(port_x + off + 0.74, 0.0, -0.78), v3(0.62, 0.30, 0.52), 0x1a1d24, &id);
    let (a, b, e) = (v3(port_x + off + 1.05, -0.02, -0.78), v3(0.9, -0.55, 1.0), v3(2.3, -0.12, 0.35));
    for i in 0..14 {
        let p = bezier(a, b, e, i as f32 / 13.0);
        s.cuboid(p, v3(0.15, 0.15, 0.15), 0xd0d6e2, &id);
    }
    // Data flowing from the unit to the computer while connected.
    if v.state == LiveState::Connected {
        for i in 0..7 {
            let u = (t * 0.5 + i as f32 / 7.0).fract();
            let p = bezier(a, b, e, u).add(v3(0.0, 0.16, 0.0));
            s.cuboid(p, v3(0.14, 0.14, 0.14), hsv(0.34 + i as f32 * 0.04, 0.7, 1.0), &id);
        }
    }
    s.bias = 0.0;
    s.paint(c);

    // What the monitor shows, drawn flat inside its screen.
    let tl = s.screen(&mon, v3(-1.5, 2.04, 0.09));
    let br = s.screen(&mon, v3(1.5, 0.22, 0.09));
    let (cx, w) = ((tl.0 + br.0) / 2, br.0 - tl.0 - 8);
    let mid = (tl.1 + br.1) / 2 - 7;
    match v.state {
        LiveState::Connected => {
            // A drive icon above the image's name.
            let (ix, iy) = (cx - 11, mid - 24);
            c.fill_rect(ix, iy, 22, 15, 0xcfe0ff);
            c.fill_rect(ix, iy + 11, 22, 4, 0x3d6fff);
            c.fill_rect(ix + 15, iy + 12, 3, 2, 0x7fffa0);
        }
        LiveState::Ejected => {
            for k in 0..4 {
                line(c, (cx - 12 + k, mid - 14 + k), (cx - 5 + k / 2, mid - 6 + k / 2), 0x7fffd0);
                line(c, (cx - 5 + k, mid - 6 + k), (cx + 12 + k / 2, mid - 24 + k / 2), 0x7fffd0);
            }
        }
        LiveState::Idle => {
            for i in 0..3 {
                let y = mid - 4 - (((t * 12.0 + i as f32 * 9.0) % 27.0) as i32);
                f.draw(c, "z", cx - 10 + i * 9, y, 7 + (i as u32) * 2, true, 0x8aa6e0);
            }
        }
        LiveState::NotPlugged => {
            f.draw(c, "?", cx - 4, mid - 26, 18, true, if (t * 2.0).fract() < 0.6 { 0xff6a3d } else { 0x7a2f1a });
        }
    }
    // The text under the icon: the title on up to two lines, then the small line.
    let tcol = if v.state == LiveState::Idle { 0x8aa6e0 } else { 0xe9eef7 };
    let mut y = mid + 2;
    for line in f.wrap(&v.screen_title, 8, true, w).iter().take(2) {
        let lw = f.width(line, 8, true);
        f.draw(c, line, cx - lw / 2, y, 8, true, tcol);
        y += 10;
    }
    let sub = f.clip(&v.screen_sub, 8, false, w);
    let sw = f.width(&sub, 8, false);
    f.draw(c, &sub, cx - sw / 2, y + 1, 8, false, 0x8896ad);

    // While unplugged, an arrow points at the port on the unit.
    if v.state == LiveState::NotPlugged && (t * 2.5).fract() < 0.6 {
        let port = s.screen(&dev, v3(1.75, 0.0, -0.78));
        let (ax, ay) = (port.0 + 38, port.1 + 12);
        for i in 0..7 {
            c.fill_rect(ax - 12 + i, ay - i, 1, 2 * i + 1, 0x3d9bff);
        }
        c.fill_rect(ax - 6, ay - 2, 16, 5, 0x3d9bff);
    }

    // Top: what is mounted and the state; bottom: the countdown and the keys.
    header(c, f, &v.title, &v.name, &v.detail, &v.state_label, state_col);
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

    fn view(state: LiveState, t: f32) -> LiveView {
        LiveView {
            t,
            state,
            title: "USB DRIVE".into(),
            name: "omarchy-4.5.0-x86.iso".into(),
            detail: "USB disk · read-only".into(),
            state_label: "Connected to computer".into(),
            screen_title: "omarchy-4.5.0-x86.iso".into(),
            screen_sub: "USB disk".into(),
            timer: Some(("unmounts in 50 min".into(), 0.8)),
            keys: "U unmount  K keep  T text  Esc back".into(),
        }
    }

    #[test]
    fn every_state_renders_something_different() {
        let Ok(f) = Fonts::load(Lang::En) else { return };
        let mut frames = Vec::new();
        for st in [LiveState::NotPlugged, LiveState::Connected, LiveState::Idle, LiveState::Ejected] {
            let mut c = Canvas::new(SCREEN_W, SCREEN_H, 0);
            render(&mut c, &f, &view(st, 3.3));
            let lit = (0..SCREEN_H).flat_map(|y| (0..SCREEN_W).map(move |x| (x, y))).filter(|(x, y)| c.get(*x, *y).unwrap_or(0) > 0x303030).count();
            assert!(lit > 800, "{st:?} looks empty ({lit} bright pixels)");
            frames.push(c.to_rgba());
        }
        for i in 0..frames.len() {
            for j in i + 1..frames.len() {
                assert_ne!(frames[i], frames[j], "states {i} and {j} look the same");
            }
        }
    }

    #[test]
    fn the_cable_curve_runs_from_the_plug_to_the_monitor() {
        let (a, b, e) = (v3(0.0, 0.0, 0.0), v3(1.0, -1.0, 1.0), v3(2.0, 0.0, 0.0));
        assert_eq!(bezier(a, b, e, 0.0), a);
        assert_eq!(bezier(a, b, e, 1.0), e);
        assert!(bezier(a, b, e, 0.5).y < 0.0, "it sags");
    }

    #[test]
    fn it_is_fast_enough_for_a_small_cpu() {
        let Ok(f) = Fonts::load(Lang::En) else { return };
        let mut c = Canvas::new(SCREEN_W, SCREEN_H, 0);
        let start = std::time::Instant::now();
        for i in 0..60 {
            render(&mut c, &f, &view(LiveState::Connected, i as f32 * 0.37));
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0 / 60.0;
        assert!(ms < 40.0, "{ms:.1} ms per frame on this machine");
    }
}
