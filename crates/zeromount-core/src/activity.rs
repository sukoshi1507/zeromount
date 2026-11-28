// SPDX-License-Identifier: MIT
//! How fast the computer is reading the presented image. While an image is presented, the kernel reads the image file
//! from the SD card for the computer, and counts the sectors it reads from each block device in
//! `/sys/dev/block/<major>:<minor>/stat`. Sampling that counter gives the read speed: a real signal for the
//! "disk activity" page (reads by anything else on the card count too, but the app is idle while a computer boots).

use std::collections::VecDeque;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// A sector, in bytes, as the kernel counts them.
const SECTOR: f64 = 512.0;

/// The statistics file of the block device that `file` lives on, if there is one.
pub fn stat_path(file: &Path) -> Option<PathBuf> {
    let dev = std::fs::metadata(file).ok()?.dev();
    let p = PathBuf::from(format!("/sys/dev/block/{}:{}/stat", libc::major(dev), libc::minor(dev)));
    p.exists().then_some(p)
}

/// The number of sectors read, from the text of a `stat` file (its third field).
pub fn sectors_read(stat: &str) -> Option<u64> {
    stat.split_whitespace().nth(2)?.parse().ok()
}

/// The smallest round number (1, 2, 5, 10, 20, 50, 100...) that is at least `v`, never less than 1: the top of the
/// scale, so the trace does not rescale at every sample.
pub fn nice_max(v: f32) -> f32 {
    let mut step = 1.0f32;
    loop {
        for m in [1.0, 2.0, 5.0] {
            if step * m >= v {
                return step * m;
            }
        }
        step *= 10.0;
    }
}

/// A read-speed meter with a short history.
#[derive(Clone, Debug)]
pub struct Meter {
    stat: Option<PathBuf>,
    last: Option<(f64, u64)>,
    history: VecDeque<f32>,
    cap: usize,
}

impl Meter {
    /// Meters the device `file` lives on; `cap` samples of history are kept (the oldest first), starting at zero.
    pub fn new(file: &Path, cap: usize) -> Self {
        // Some file systems (btrfs, overlay) have no device of their own: fall back on the SD card as a whole.
        let stat = stat_path(file).or_else(|| Some(PathBuf::from("/sys/block/mmcblk0/stat")).filter(|p| p.exists()));
        Meter { stat, last: None, history: std::iter::repeat(0.0).take(cap).collect(), cap }
    }

    /// A meter with a given history and no device, for demos and tests.
    pub fn with_history(history: Vec<f32>) -> Self {
        let cap = history.len();
        Meter { stat: Some(PathBuf::new()), last: None, history: history.into(), cap }
    }

    /// False when the file's device has no statistics: the page says so instead of drawing a flat line.
    pub fn available(&self) -> bool {
        self.stat.is_some()
    }

    /// Reads the counter now. `secs` is any steadily increasing clock.
    pub fn sample(&mut self, secs: f64) {
        let Some(path) = &self.stat else { return };
        if let Some(n) = std::fs::read_to_string(path).ok().as_deref().and_then(sectors_read) {
            self.push_counter(secs, n);
        }
    }

    /// Adds a sample from a sector counter: the speed is what it grew by since the last one.
    pub fn push_counter(&mut self, secs: f64, sectors: u64) {
        let speed = match self.last {
            Some((t0, n0)) if secs > t0 && sectors >= n0 => ((sectors - n0) as f64 * SECTOR / (secs - t0) / 1e6) as f32,
            _ => 0.0, // the first sample, or a counter that started over
        };
        self.last = Some((secs, sectors));
        self.history.push_back(speed);
        while self.history.len() > self.cap {
            self.history.pop_front();
        }
    }

    /// The speeds in MB/s, the oldest first.
    pub fn history(&self) -> Vec<f32> {
        self.history.iter().copied().collect()
    }

    pub fn latest(&self) -> f32 {
        self.history.back().copied().unwrap_or(0.0)
    }

    pub fn peak(&self) -> f32 {
        self.history.iter().copied().fold(0.0, f32::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sectors_are_the_third_field_of_the_stat_file() {
        let stat = "  123456    7890 4567890   34567  20000   300 1000000   5000      0   9000   39000        0        0        0        0        0        0\n";
        assert_eq!(sectors_read(stat), Some(4_567_890));
        assert_eq!(sectors_read("1 2"), None);
        assert_eq!(sectors_read("a b c"), None);
    }

    #[test]
    fn a_file_in_the_temp_folder_has_or_has_not_a_device_but_never_panics() {
        let t = tempfile::tempdir().unwrap();
        let f = t.path().join("x.img");
        std::fs::write(&f, "x").unwrap();
        let _ = stat_path(&f); // a tmpfs may have no entry: None is fine
        assert_eq!(stat_path(&t.path().join("missing")), None);
    }

    #[test]
    fn the_scale_is_a_round_number_that_fits_the_peak() {
        for (v, want) in [(0.0, 1.0), (0.9, 1.0), (1.01, 2.0), (3.0, 5.0), (7.5, 10.0), (12.0, 20.0), (48.0, 50.0), (51.0, 100.0), (999.0, 1000.0)] {
            assert_eq!(nice_max(v), want, "{v}");
        }
    }

    #[test]
    fn speed_is_the_growth_of_the_counter_over_the_time_between_samples() {
        let mut m = Meter::with_history(vec![0.0; 4]);
        m.push_counter(10.0, 1_000_000);
        assert_eq!(m.latest(), 0.0, "no speed from a single reading... ");
        m.push_counter(11.0, 1_000_000 + 40_000); // 40 000 sectors in one second
        let want = 40_000.0 * 512.0 / 1e6;
        assert!((m.latest() - want as f32).abs() < 1e-3, "{} vs {want}", m.latest());
        m.push_counter(13.0, 1_000_000 + 40_000 + 40_000); // the same amount over two seconds: half the speed
        assert!((m.latest() - want as f32 / 2.0).abs() < 1e-3);
        m.push_counter(14.0, 5); // the counter started over
        assert_eq!(m.latest(), 0.0);
    }

    #[test]
    fn the_history_is_bounded_oldest_first_and_has_a_peak() {
        let mut m = Meter::with_history(vec![0.0; 5]);
        for (i, n) in [0u64, 20_000, 20_000, 60_000, 60_000, 60_000, 60_000].iter().enumerate() {
            m.push_counter(i as f64, *n);
        }
        let h = m.history();
        assert_eq!(h.len(), 5);
        assert_eq!(h[4], 0.0, "the newest is last");
        assert!(m.peak() > 15.0 && m.peak() < 25.0, "40 000 sectors in a second is about 20 MB/s, got {}", m.peak());
    }

    #[test]
    fn a_meter_on_a_real_file_reads_the_counter_when_there_is_one() {
        let t = tempfile::tempdir().unwrap();
        let stat = t.path().join("stat");
        std::fs::write(&stat, "1 0 1000 0 0 0 0 0 0 0 0\n").unwrap();
        let mut m = Meter::with_history(vec![0.0; 3]);
        m.stat = Some(stat.clone());
        m.sample(1.0);
        std::fs::write(&stat, "1 0 21000 0 0 0 0 0 0 0 0\n").unwrap();
        m.sample(2.0);
        assert!((m.latest() - 10.24).abs() < 0.01, "20 000 sectors in a second, got {}", m.latest());
        assert!(m.available());
    }
}
