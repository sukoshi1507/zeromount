// SPDX-License-Identifier: MIT
//! Two small original chiptunes, in the spirit of the old cracktros. `Track::Downloads` (Downloads page): a triangle bass, a quick
//! pulse arpeggio, a square lead and noise drums, in A minor at 150 bpm, 8 bars that loop. It is synthesised here
//! (no sample, no file) and sent to `pw-cat` (or `aplay`); without a player or a sound card the app is simply silent.

use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use std::f32::consts::TAU;
use std::sync::OnceLock;
use zeromount_ui::demo;

pub const RATE: u32 = 22_050;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Track {
    /// A-minor loop for the Downloads page (8 bars).
    Downloads,
    /// D-minor track of the "How to connect" demo: 32 bars, the same bar lines as the scenes in zeromount-ui.
    Demo,
}

/// Renders a track once and keeps it: the demo track takes a moment on a small CPU, so `prewarm` does it early.
pub fn pcm(track: Track) -> &'static [i16] {
    static DL: OnceLock<Vec<i16>> = OnceLock::new();
    static DEMO: OnceLock<Vec<i16>> = OnceLock::new();
    match track {
        Track::Downloads => DL.get_or_init(render_downloads),
        Track::Demo => DEMO.get_or_init(render_demo),
    }
}

/// Renders the tracks on a background thread, so the first time one plays there is no wait.
pub fn prewarm() {
    std::thread::spawn(|| {
        pcm(Track::Demo);
        pcm(Track::Downloads);
    });
}

/// Renders a track from scratch (tests and the WAV export use the cached `pcm`).
pub fn render(track: Track) -> Vec<i16> {
    pcm(track).to_vec()
}
const BPM: f32 = demo::BPM;
const STEPS_PER_BAR: usize = 16;
const BARS: usize = 8;

/// (chord root as a MIDI note, major?) per bar: Am F C G | Am F G E
const CHORDS: [(i32, bool); BARS] = [(45, false), (41, true), (48, true), (43, true), (45, false), (41, true), (43, true), (40, true)];

/// The lead, one entry per sixteenth: a MIDI note starts a note, -1 holds it, 0 is a rest.
const LEAD: [[i16; STEPS_PER_BAR]; BARS] = [
    [76, -1, -1, 72, 74, -1, 72, -1, 69, -1, -1, 72, 76, -1, 74, -1],
    [77, -1, -1, 72, 74, -1, 72, -1, 69, -1, -1, 72, 77, -1, 76, -1],
    [79, -1, -1, 76, 72, -1, 76, -1, 79, -1, -1, 76, 74, -1, 72, -1],
    [74, -1, -1, 71, 74, -1, 79, -1, 74, -1, 71, -1, 67, -1, 71, -1],
    [81, -1, -1, 76, 72, -1, 76, -1, 81, -1, -1, 76, 74, -1, 72, -1],
    [81, -1, -1, 77, 72, -1, 77, -1, 81, -1, -1, 77, 76, -1, 74, -1],
    [79, -1, -1, 74, 71, -1, 74, -1, 79, -1, 74, -1, 71, -1, 67, -1],
    [76, -1, -1, 71, 68, -1, 71, -1, 76, -1, -1, 80, 76, -1, -1, -1],
];

fn freq(midi: i32) -> f32 {
    440.0 * 2f32.powf((midi as f32 - 69.0) / 12.0)
}

fn pulse(phase: f32, duty: f32) -> f32 {
    if phase.fract() < duty { 1.0 } else { -1.0 }
}

fn triangle(phase: f32) -> f32 {
    let p = phase.fract();
    if p < 0.5 { 4.0 * p - 1.0 } else { 3.0 - 4.0 * p }
}

/// A tiny deterministic noise source.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 23) as f32 - 1.0
    }
}

/// Renders the Downloads loop as mono signed 16-bit samples.
fn render_downloads() -> Vec<i16> {
    let step_len = (RATE as f32 * 60.0 / BPM / 4.0) as usize; // a sixteenth
    let total = step_len * STEPS_PER_BAR * BARS;
    let mut out = vec![0f32; total];
    let mut noise = Noise(0x1234_5678);
    let sr = RATE as f32;

    // Hold lengths of the lead notes, in steps.
    let mut lead_len = [[0usize; STEPS_PER_BAR]; BARS];
    for b in 0..BARS {
        for s in 0..STEPS_PER_BAR {
            if LEAD[b][s] > 0 {
                let mut n = 1;
                while s + n < STEPS_PER_BAR && LEAD[b][s + n] == -1 {
                    n += 1;
                }
                lead_len[b][s] = n;
            }
        }
    }

    for bar in 0..BARS {
        let (root, major) = CHORDS[bar];
        let third = if major { 4 } else { 3 };
        let tones = [root + 12, root + 12 + third, root + 12 + 7, root + 24];
        for s in 0..STEPS_PER_BAR {
            let start = (bar * STEPS_PER_BAR + s) * step_len;
            for i in 0..step_len {
                let t = i as f32 / sr; // seconds since the step began
                let frac = i as f32 / step_len as f32;
                let mut v = 0.0;

                // Arpeggio: one chord tone per sixteenth, a plucked 25% pulse.
                let arp = freq(tones[s % 4]);
                v += 0.13 * pulse(arp * t + (s as f32) * 0.37, 0.25) * (1.0 - frac * 0.8);

                // Bass: triangle on the eighths, jumping an octave on the off-beats.
                if s % 2 == 0 {
                    let oct = if s % 4 == 2 { 12 } else { 0 };
                    let n = root + oct;
                    v += 0.30 * triangle(freq(n) * t) * (1.0 - frac * 0.35);
                }

                // Lead: square with a touch of vibrato, from the notes' own start.
                let held = (0..=s).rev().find(|k| LEAD[bar][*k] > 0 && *k + lead_len[bar][*k] > s);
                if let Some(k) = held {
                    let note = LEAD[bar][k] as i32;
                    let into = ((s - k) * step_len + i) as f32 / sr;
                    let len = lead_len[bar][k] as f32 * step_len as f32 / sr;
                    let vib = 1.0 + 0.004 * (into * 38.0).sin();
                    let env = (1.0 - into / len).clamp(0.0, 1.0).powf(0.6) * (into / 0.004).min(1.0);
                    v += 0.20 * pulse(freq(note) * vib * into, 0.5) * env;
                }

                // Drums: kick on the beats, snare on 2 and 4, closed hat on the eighths.
                if s % 4 == 0 {
                    let tk = (s % 4) as f32 * 0.0 + t;
                    if tk < 0.12 {
                        let f = 150.0 * (-tk * 22.0).exp() + 42.0;
                        v += 0.34 * (tk * f * std::f32::consts::TAU).sin() * (1.0 - tk / 0.12);
                    }
                }
                if s % 8 == 4 && t < 0.10 {
                    v += 0.22 * noise.next() * (1.0 - t / 0.10).powi(2);
                }
                if s % 2 == 0 && t < 0.03 {
                    v += 0.07 * noise.next() * (1.0 - t / 0.03);
                }
                out[start + i] += v;
            }
        }
    }
    // A little headroom and a soft clip; fade the last few milliseconds so the loop point never clicks.
    let fade = (RATE as usize) / 100;
    out.iter()
        .enumerate()
        .map(|(i, x)| {
            let tail = ((total - i) as f32 / fade as f32).min(1.0);
            ((x * 0.8).tanh() * tail * 24_000.0) as i16
        })
        .collect()
}

// ---- the demo track ---------------------------------------------------------------------------------------

/// Bass roots (MIDI) per chord of the 4-bar progression Dm | Bb | F | C, and whether the chord is major.
const DEMO_PROG: [(i32, bool); 4] = [(50, false), (46, true), (53, true), (48, true)];

/// The lead, one motif per chord of the progression, in sixteenths (a note starts it, -1 holds, 0 rests).
const DEMO_LEAD: [[i16; 16]; 4] = [
    [74, -1, 77, -1, 81, -1, 77, -1, 74, -1, 77, -1, 79, -1, 77, -1],
    [82, -1, 79, -1, 77, -1, 74, -1, 82, -1, 79, -1, 77, -1, 79, -1],
    [81, -1, 77, -1, 72, -1, 77, -1, 81, -1, 84, -1, 81, -1, 77, -1],
    [79, -1, -1, 76, 79, -1, 84, -1, 79, -1, 76, -1, 72, -1, 76, -1],
];

#[derive(Clone, Copy, Default)]
struct DemoBar {
    kick: u8,   // 0 none, 1 first beat only, 2 four on the floor
    snare: bool,
    hat: u8,    // 0 none, 1 eighths, 2 sixteenths
    bass: bool,
    arp: u8,    // 0 none, 1 slow pad, 2 fast arpeggio
    lead: Option<i32>, // octave shift
    riser: bool,
    crash: bool,
}

/// What plays in each of the 32 bars, following the scenes: title 0-3, switch 4-11, port 12-19, boot 20-27,
/// thanks 28-31.
fn demo_bar(bar: usize) -> DemoBar {
    let full = DemoBar { kick: 2, snare: true, hat: 1, bass: true, arp: 2, ..Default::default() };
    match bar {
        0 => DemoBar { arp: 1, ..Default::default() },
        1 => DemoBar { arp: 2, kick: 1, ..Default::default() },
        2 => DemoBar { arp: 2, kick: 2, hat: 1, ..Default::default() },
        3 => DemoBar { arp: 2, kick: 2, hat: 2, snare: true, riser: true, ..Default::default() },
        4 => DemoBar { crash: true, ..full },
        5..=7 => full,
        8..=11 => DemoBar { lead: Some(0), ..full },
        12 => DemoBar { lead: Some(0), hat: 2, crash: true, ..full },
        13..=15 => DemoBar { lead: Some(0), hat: 2, ..full },
        16..=19 => DemoBar { lead: Some(12), hat: 2, ..full },
        20 | 21 => DemoBar { arp: 1, riser: bar == 21, ..Default::default() },
        22 => DemoBar { lead: Some(12), crash: true, ..full },
        23..=26 => DemoBar { lead: Some(12), hat: 2, ..full },
        27 => DemoBar { lead: Some(12), hat: 2, riser: true, ..full },
        28 => DemoBar { lead: Some(12), hat: 2, crash: true, ..full },
        _ => DemoBar { lead: Some(12), hat: 2, ..full },
    }
}

fn render_demo() -> Vec<i16> {
    let step_len = RATE as usize / 10; // a sixteenth at 150 bpm is 0.1 s
    let bars = demo::TOTAL_BARS as usize;
    let total = step_len * STEPS_PER_BAR * bars;
    let mut out = vec![0f32; total];
    let mut noise = Noise(0x9e37_79b9);
    let sr = RATE as f32;
    const ARP_ORDER: [usize; 16] = [0, 1, 2, 3, 2, 1, 0, 1, 2, 3, 2, 1, 0, 2, 1, 3];

    for bar in 0..bars {
        let cfg = demo_bar(bar);
        let (root, major) = DEMO_PROG[bar % 4];
        let third = if major { 4 } else { 3 };
        let tones = [root + 12, root + 12 + third, root + 12 + 7, root + 24];
        let bar_len = (step_len * STEPS_PER_BAR) as f32;
        for s in 0..STEPS_PER_BAR {
            let start = (bar * STEPS_PER_BAR + s) * step_len;
            // How long the lead note that is sounding at this step has been playing (steps), and how long it lasts.
            let motif = &DEMO_LEAD[bar % 4];
            let held = (0..=s).rev().find(|k| motif[*k] > 0);
            let note_len = held.map(|k| 1 + (k + 1..STEPS_PER_BAR).take_while(|j| motif[*j] == -1).count());
            for i in 0..step_len {
                let t = i as f32 / sr;
                let frac = i as f32 / step_len as f32;
                let in_bar = (s * step_len + i) as f32 / bar_len;
                let mut v = 0.0;

                // Arpeggio: a thin pulse whose width sweeps; a slow pad of long notes in the quiet bars.
                match cfg.arp {
                    2 => {
                        let f = freq(tones[ARP_ORDER[s]]);
                        let duty = 0.15 + 0.10 * (in_bar * TAU + bar as f32).sin();
                        v += 0.11 * pulse(f * t + s as f32 * 0.21, duty) * (1.0 - frac * 0.7);
                    }
                    1 => {
                        let f = freq(tones[(s / 4) % 4]);
                        v += 0.09 * pulse(f * t, 0.5) * (0.6 + 0.4 * (in_bar * TAU * 2.0).sin());
                    }
                    _ => {}
                }

                // Bass: triangle with a bite of square, eighths with octave jumps on the off-beats.
                if cfg.bass && s % 2 == 0 {
                    let n = root + if s % 4 == 2 { 12 } else { 0 };
                    let ph = freq(n) * t;
                    v += 0.28 * triangle(ph) * (1.0 - frac * 0.25) + 0.05 * pulse(ph, 0.5) * (1.0 - frac);
                }

                // Lead: square with vibrato, an octave up in the later parts.
                if let (Some(shift), Some(k), Some(len)) = (cfg.lead, held, note_len) {
                    if k + len > s {
                        let into = ((s - k) * step_len + i) as f32 / sr;
                        let dur = len as f32 * step_len as f32 / sr;
                        let vib = 1.0 + 0.005 * (into * 40.0).sin() * smooth_in(into, 0.12);
                        let env = (1.0 - into / dur).clamp(0.0, 1.0).powf(0.5) * (into / 0.004).min(1.0);
                        let f = freq(motif[k] as i32 + shift) * vib;
                        v += 0.17 * pulse(f * into, 0.5) * env + 0.07 * pulse(f * 2.0 * into, 0.25) * env;
                    }
                }

                // Drums.
                let kick_here = match cfg.kick {
                    2 => s % 4 == 0,
                    1 => s == 0,
                    _ => false,
                };
                if kick_here && t < 0.13 {
                    let f = 160.0 * (-t * 24.0).exp() + 44.0;
                    v += 0.36 * (t * f * TAU).sin() * (1.0 - t / 0.13);
                }
                if cfg.snare && s % 8 == 4 && t < 0.12 {
                    v += 0.20 * noise.next() * (1.0 - t / 0.12).powi(2) + 0.12 * (t * 190.0 * TAU).sin() * (1.0 - t / 0.12);
                }
                let hat_here = match cfg.hat {
                    2 => true,
                    1 => s % 2 == 0,
                    _ => false,
                };
                if hat_here && t < 0.025 {
                    v += if s % 4 == 2 { 0.07 } else { 0.045 } * noise.next() * (1.0 - t / 0.025);
                }
                if cfg.crash && s == 0 {
                    let tc = t;
                    if tc < 0.10 {
                        v += 0.16 * noise.next() * (1.0 - tc / 0.10);
                    }
                }
                // A riser over the whole bar: a sweep up with noise.
                if cfg.riser {
                    let g = in_bar;
                    let f = 300.0 + 2600.0 * g * g;
                    v += 0.09 * g * ((s * step_len + i) as f32 / sr * f * TAU).sin() + 0.06 * g * g * noise.next();
                }
                out[start + i] += v;
            }
        }
    }
    let fade = (RATE as usize) / 100;
    out.iter()
        .enumerate()
        .map(|(i, x)| {
            let tail = ((total - i) as f32 / fade as f32).min(1.0);
            ((x * 0.8).tanh() * tail * 24_000.0) as i16
        })
        .collect()
}

fn smooth_in(x: f32, over: f32) -> f32 {
    (x / over).clamp(0.0, 1.0)
}

/// A WAV file of the loop, to listen to it outside the app.
pub fn wav(samples: &[i16]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + samples.len() * 2);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&RATE.to_le_bytes());
    b.extend_from_slice(&(RATE * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

/// The loop playing through a player process until dropped.
pub struct Music {
    child: Child,
    stop: Arc<AtomicBool>,
}

impl Music {
    /// None when no player can be started: the app stays silent. PipeWire (`pw-cat`) is tried first, since that is
    /// what routes the sound on the OS image (speaker, Bluetooth headphones); `aplay` is the fallback.
    pub fn start(track: Track, offset_secs: f32) -> Option<Music> {
        let rate = RATE.to_string();
        let players: [(&str, Vec<&str>); 2] = [
            ("pw-cat", vec!["--playback", "--raw", "--rate", &rate, "--channels", "1", "--format", "s16", "-"]),
            ("aplay", vec!["-q", "-t", "raw", "-f", "S16_LE", "-r", &rate, "-c", "1", "-D", "default"]),
        ];
        let mut child = players.iter().find_map(|(cmd, args)| {
            Command::new(cmd).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()
        })?;
        let mut stdin = child.stdin.take()?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        std::thread::spawn(move || {
            let samples = pcm(track);
            let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            // Start `offset_secs` into the loop (the demo jumps between scenes), then loop from the top. The player
            // runs in real time, so the pipe paces this loop; a killed player ends it with a write error.
            let first = (((offset_secs.max(0.0) * RATE as f32) as usize) % samples.len()) * 2;
            let mut chunk = &bytes[first..];
            while !flag.load(Ordering::Relaxed) {
                if stdin.write_all(chunk).is_err() {
                    break;
                }
                chunk = &bytes;
            }
        });
        Some(Music { child, stop })
    }
}

impl Drop for Music {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(pcm: &[i16]) -> (i32, f64) {
        let peak = pcm.iter().map(|s| (*s as i32).abs()).max().unwrap();
        let rms = (pcm.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / pcm.len() as f64).sqrt();
        (peak, rms)
    }

    #[test]
    fn the_downloads_loop_is_eight_bars_audible_and_never_clips() {
        let pcm = render(Track::Downloads);
        let bar = (RATE as f32 * 60.0 / BPM * 4.0) as usize;
        assert!((pcm.len() as i64 - (bar * BARS) as i64).abs() < 64, "{} samples", pcm.len());
        let (peak, rms) = stats(&pcm);
        assert!(peak > 8_000 && peak < 30_000, "peak {peak}");
        assert!(rms > 1_500.0, "rms {rms}");
        assert!(pcm.last().copied().unwrap().abs() < 400, "fades out to the loop point");
        assert_eq!(render_downloads(), pcm, "deterministic");
    }

    #[test]
    fn every_downloads_bar_has_sound() {
        let pcm = render(Track::Downloads);
        let bar = pcm.len() / BARS;
        for b in 0..BARS {
            let e: f64 = pcm[b * bar..(b + 1) * bar].iter().map(|s| (*s as f64).powi(2)).sum();
            assert!(e > 1e9, "bar {b} is silent");
        }
    }

    #[test]
    fn the_demo_track_lasts_exactly_as_long_as_the_demo() {
        assert_eq!(RATE as usize % 10, 0, "a sixteenth is a whole number of samples");
        let pcm = render(Track::Demo);
        let expected = (demo::LENGTH * RATE as f32) as i64;
        assert!((pcm.len() as i64 - expected).abs() < 64, "{} samples, the demo lasts {}", pcm.len(), expected);
    }

    #[test]
    fn the_demo_track_is_loud_enough_never_clips_and_has_dynamics() {
        let pcm = render(Track::Demo);
        let (peak, rms) = stats(&pcm);
        assert!(peak > 10_000 && peak < 30_000, "peak {peak}");
        assert!(rms > 2_000.0, "rms {rms}");
        let bar = pcm.len() / demo::TOTAL_BARS as usize;
        let energy = |b: usize| pcm[b * bar..(b + 1) * bar].iter().map(|s| (*s as f64).powi(2)).sum::<f64>();
        for b in 0..demo::TOTAL_BARS as usize {
            assert!(energy(b) > 5e8, "bar {b} is silent");
        }
        assert!(energy(5) > energy(0) * 2.0, "the first bar is the quiet intro");
        assert!(energy(20) < energy(18) * 0.6, "the break (bar 21) is quieter than the full parts");
        assert!(pcm.last().copied().unwrap().abs() < 400);
        assert_eq!(render_demo(), pcm, "deterministic");
    }

    #[test]
    fn the_scene_changes_fall_on_bar_lines_of_the_music() {
        // The demo's scene starts are whole bars of the music's tempo.
        let bar_samples = (RATE as f32 * demo::BAR) as usize;
        for start in demo::scene_starts() {
            let s = (start * RATE as f32) as usize;
            assert!((s % bar_samples == 0) || (s % bar_samples) > bar_samples - 3, "scene at {start}s is off the bar line");
        }
    }

    #[test]
    fn wav_header_is_valid() {
        let w = wav(&[1, -1, 2]);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()), 6);
        assert_eq!(w.len(), 44 + 6);
    }
}
