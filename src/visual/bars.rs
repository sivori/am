// SPDX-FileCopyrightText: 2026 sivori
//
// SPDX-License-Identifier: GPL-3.0-or-later

//! A decorative bar animation. It is NOT driven by the audio: heights come
//! from layered sine waves seeded per track, eased so they rise quickly and
//! fall slowly like a real analyser, and they sink to the floor when
//! playback pauses.

use std::{
    f64::consts::TAU,
    hash::{DefaultHasher, Hash as _, Hasher as _},
};

use super::{Palette, RESET};

/// Eighth-block glyphs, from 1/8 to a full cell.
const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// Height the bars settle to while paused (the renderer still draws a
/// one-eighth floor line on the bottom row, so the row never vanishes).
const FLOOR: f64 = 0.0;

#[derive(Debug, Clone)]
pub struct Bars {
    seed: u64,
    /// Seconds of *playing* time; frozen while paused.
    clock: f64,
    levels: Vec<f64>,
}

impl Default for Bars {
    fn default() -> Self {
        Self::new("")
    }
}

impl Bars {
    pub fn new(key: &str) -> Self {
        let mut bars = Self {
            seed: 0,
            clock: 0.0,
            levels: Vec::new(),
        };
        bars.reseed(key);
        bars
    }

    /// Give each track its own motion. Current heights are kept so the
    /// switch is a smooth morph rather than a jump.
    pub fn reseed(&mut self, key: &str) {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        self.seed = hasher.finish();
    }

    #[cfg(test)]
    pub fn levels(&self) -> &[f64] {
        &self.levels
    }

    /// Step the animation by `dt` seconds for `count` bars.
    pub fn advance(&mut self, dt: f64, playing: bool, count: usize) {
        let dt = dt.clamp(0.0, 0.5);
        self.levels.resize(count, FLOOR);

        if playing {
            self.clock += dt;
        }

        for i in 0..count {
            let target = if playing {
                target_level(self.seed, i, count, self.clock)
            } else {
                FLOOR
            };

            let level = &mut self.levels[i];
            // Fast attack, slower release; slowest when settling after pause.
            let rate = match (playing, target > *level) {
                (true, true) => 18.0,
                (true, false) => 7.0,
                (false, _) => 4.0,
            };
            *level += (target - *level) * (1.0 - (-rate * dt).exp());
        }
    }

    /// Render `rows` lines, top line first. Bars are one cell wide with a
    /// one-cell gap; each row is tinted along the palette's gradient.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    pub fn render(&self, rows: usize, palette: Palette) -> Vec<String> {
        (0..rows)
            .rev()
            .map(|row| {
                let t = if rows > 1 {
                    row as f64 / (rows - 1) as f64
                } else {
                    0.0
                };
                let mut line = palette.low.lerp(palette.high, t).fg();

                for (i, level) in self.levels.iter().enumerate() {
                    if i > 0 {
                        line.push(' ');
                    }
                    let eighths = (level * (rows * 8) as f64 - (row * 8) as f64)
                        .round()
                        .clamp(0.0, 8.0) as usize;
                    line.push(match (eighths, row) {
                        (0, 0) => BLOCKS[0], // keep a visible floor
                        (0, _) => ' ',
                        (n, _) => BLOCKS[n - 1],
                    });
                }

                line += RESET;
                line
            })
            .collect()
    }
}

/// Deterministic height in `0.05..=1` for bar `i` of `n` at time `t`.
///
/// Three sine layers whose frequencies drift smoothly across the bars (so
/// neighbours move together, like adjacent frequency bands), plus a slow
/// "swell" travelling across the row. Lower bars sit taller, like bass.
#[expect(clippy::cast_precision_loss, clippy::many_single_char_names)]
fn target_level(seed: u64, i: usize, n: usize, t: f64) -> f64 {
    let x = if n > 1 {
        i as f64 / (n - 1) as f64
    } else {
        0.0
    };
    let r = |k: u64| unit(splitmix(seed ^ k));

    let mut wave = 0.0;
    for (k, (amp, base_hz)) in [(0.45, 0.7), (0.30, 1.3), (0.25, 2.1)]
        .into_iter()
        .enumerate()
    {
        let k = k as u64 + 1;
        // Max ≈ 2.1 × 1.2 × 1.5 ≈ 3.8 Hz, safely under the ~6 Hz a 12 fps
        // redraw can show without aliasing into jitter.
        let hz = base_hz * (0.8 + 0.4 * r(k)) * (1.0 + 0.5 * x);
        let phase = TAU * r(k * 31) + x * (2.0 + 3.0 * r(k * 57));
        wave += amp * (0.5 + 0.5 * (TAU * hz * t + phase).sin());
    }

    let swell = 0.5 + 0.5 * (TAU * 0.23 * t - x * 3.0 + TAU * r(99)).sin();
    let tilt = 1.0 - 0.45 * x;

    // Averaged sines bunch up around 0.5; the power curve pushes quiet
    // moments down and lets peaks reach the top row.
    let raw = 0.6 * wave + 0.4 * swell;
    (tilt * 1.25 * raw.powf(1.7)).clamp(0.05, 1.0)
}

fn splitmix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Map a hash to `0..1`.
#[expect(clippy::cast_precision_loss)]
fn unit(h: u64) -> f64 {
    (h >> 11) as f64 / (1u64 << 53) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(s: &str) -> String {
        anstream::adapter::strip_str(s).to_string()
    }

    #[test]
    fn targets_stay_in_range_and_are_deterministic() {
        for i in 0..24 {
            for step in 0..200 {
                let t = f64::from(step) * 0.05;
                let a = target_level(42, i, 24, t);
                assert!((0.05..=1.0).contains(&a), "{a}");
                assert!((a - target_level(42, i, 24, t)).abs() < f64::EPSILON);
            }
        }
    }

    #[test]
    fn different_tracks_move_differently() {
        let a = Bars::new("track-a");
        let b = Bars::new("track-b");
        assert_ne!(a.seed, b.seed);
    }

    #[test]
    fn rises_while_playing_and_sinks_when_paused() {
        let mut bars = Bars::new("x");
        for _ in 0..30 {
            bars.advance(1.0 / 12.0, true, 16);
        }
        let playing_avg: f64 = bars.levels().iter().sum::<f64>() / 16.0;
        assert!(playing_avg > 0.2, "{playing_avg}");

        for _ in 0..60 {
            bars.advance(1.0 / 12.0, false, 16);
        }
        assert!(bars.levels().iter().all(|l| *l < 0.02));
    }

    #[test]
    fn clock_freezes_while_paused() {
        let mut bars = Bars::new("x");
        bars.advance(0.2, true, 4);
        let clock = bars.clock;
        bars.advance(0.2, false, 4);
        assert!((bars.clock - clock).abs() < f64::EPSILON);
    }

    #[test]
    fn render_shape_and_floor() {
        let mut bars = Bars::new("x");
        bars.advance(0.0, false, 5);

        let lines = bars.render(3, Palette::DEFAULT);
        assert_eq!(lines.len(), 3);
        // 5 bars + 4 gaps
        assert!(lines.iter().all(|l| strip(l).chars().count() == 9));
        // Silent: empty upper rows, a floor line at the bottom.
        assert_eq!(strip(&lines[0]).trim(), "");
        assert_eq!(strip(&lines[2]), "▁ ▁ ▁ ▁ ▁");
    }

    #[test]
    fn full_level_fills_every_row() {
        let bars = Bars {
            seed: 0,
            clock: 0.0,
            levels: vec![1.0, 0.5],
        };
        let lines: Vec<String> = bars
            .render(2, Palette::DEFAULT)
            .iter()
            .map(|l| strip(l))
            .collect();
        assert_eq!(lines, ["█  ", "█ █"]);
    }
}
