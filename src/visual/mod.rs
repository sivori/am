// SPDX-FileCopyrightText: 2026 sivori
//
// SPDX-License-Identifier: GPL-3.0-or-later

//! Terminal visuals for `am now --watch`: album art drawn with half-block
//! characters and a decorative bar animation tinted from the cover.

pub mod art;
pub mod bars;
pub mod kitty;

pub use art::Artwork;
pub use bars::Bars;
pub use kitty::ArtStyle;

pub const RESET: &str = "\x1b[0m";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color(pub u8, pub u8, pub u8);

impl Color {
    /// 24-bit foreground escape.
    pub fn fg(self) -> String {
        format!("\x1b[38;2;{};{};{}m", self.0, self.1, self.2)
    }

    /// 24-bit background escape.
    pub fn bg(self) -> String {
        format!("\x1b[48;2;{};{};{}m", self.0, self.1, self.2)
    }

    /// Linear blend towards `other`; `t` is clamped to `0..=1`.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_lossless
    )]
    pub fn lerp(self, other: Self, t: f64) -> Self {
        let t = t.clamp(0.0, 1.0);
        let mix = |a: u8, b: u8| (a as f64 + (b as f64 - a as f64) * t).round() as u8;
        Self(
            mix(self.0, other.0),
            mix(self.1, other.1),
            mix(self.2, other.2),
        )
    }
}

/// Gradient used by the bars: `low` at the floor, `high` at the peak.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub low: Color,
    pub high: Color,
}

impl Palette {
    /// Used before artwork arrives, or when a track has none. Matches the
    /// blue/magenta that `am` already uses for artist and album.
    pub const DEFAULT: Self = Self {
        low: Color(90, 140, 255),
        high: Color(215, 110, 255),
    };
}
