// SPDX-License-Identifier: MIT
//! The music: the chiptune synthesiser, the two tracks and the player live in zerostack-cardputer3d. This module keeps
//! what depends on ZeroMount's own demo: the track and the scenes must last the same and change on the same bars.

pub use zerostack_cardputer3d::chiptune::*;

#[cfg(test)]
mod tests {
    use super::*;
    use zeromount_ui::demo;

    #[test]
    fn the_demo_track_lasts_exactly_as_long_as_the_demo() {
        let pcm = render(Track::Demo);
        let expected = (demo::LENGTH * RATE as f32) as i64;
        assert!((pcm.len() as i64 - expected).abs() < 64, "{} samples, the demo lasts {}", pcm.len(), expected);
        assert_eq!(demo::TOTAL_BARS as usize, DEMO_BARS);
        assert_eq!(demo::BPM, BPM);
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
}
