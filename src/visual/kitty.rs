// SPDX-FileCopyrightText: 2026 sivori
//
// SPDX-License-Identifier: GPL-3.0-or-later

//! Full-resolution cover art through the kitty graphics protocol's Unicode
//! placeholders (kitty, Ghostty).
//!
//! The image is uploaded once per track with a *virtual* placement. The
//! frame then draws ordinary text cells, U+10EEEE plus two combining marks
//! for the cell's row and column, coloured with the image id; the terminal
//! paints the matching slice of the image in each. Because the art is just
//! text, the redraw-in-place frame writer needs no special handling for it.

use std::{
    fmt::Write as _,
    sync::atomic::{AtomicU32, Ordering},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};

use super::{Color, RESET};

const PLACEHOLDER: char = '\u{10EEEE}';

/// Row/column numbers, encoded as combining marks (the first entries of
/// kitty's `rowcolumn-diacritics.txt`). Enough for a 16×16 cell image.
const DIACRITICS: [char; 16] = [
    '\u{0305}', '\u{030D}', '\u{030E}', '\u{0310}', '\u{0312}', '\u{033D}', '\u{033E}', '\u{033F}',
    '\u{0346}', '\u{034A}', '\u{034B}', '\u{034C}', '\u{0350}', '\u{0351}', '\u{0352}', '\u{0357}',
];

/// Base64 payload per escape sequence; the protocol caps chunks at 4096.
const CHUNK: usize = 4096;

/// How cover art is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ArtStyle {
    /// Kitty graphics where the terminal is known to support it, else blocks
    Auto,
    /// Full-resolution image (kitty, Ghostty; not inside tmux)
    Kitty,
    /// Coloured half-block characters, which work in any 24-bit terminal
    Blocks,
}

impl ArtStyle {
    /// Resolve `Auto` from the environment.
    pub fn resolve(self) -> Self {
        match self {
            Self::Auto if supports_kitty(|key| std::env::var(key).ok()) => Self::Kitty,
            Self::Auto => Self::Blocks,
            style => style,
        }
    }
}

/// Whether this terminal draws kitty Unicode placeholders. Inside tmux or
/// screen the escapes are swallowed unless passthrough is configured, and
/// variables like `TERM_PROGRAM` describe the outer terminal, so say no.
pub fn supports_kitty(env: impl Fn(&str) -> Option<String>) -> bool {
    let term = env("TERM").unwrap_or_default();
    if env("TMUX").is_some() || env("STY").is_some() || term.starts_with("screen") {
        return false;
    }

    let program = env("TERM_PROGRAM");
    term == "xterm-kitty"
        || term == "xterm-ghostty"
        || program.as_deref() == Some("ghostty")
        || (program.is_none() && env("KITTY_WINDOW_ID").is_some())
}

/// A fresh image id: unique within this process, and mixed with the pid so
/// two `am` instances in one terminal don't replace each other's covers.
/// Ids stay below 2^24 so they fit in a 24-bit foreground colour.
pub fn next_image_id() -> u32 {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let base = ((std::process::id() & 0x7FF) | 0x800) << 12;
    base | (COUNTER.fetch_add(1, Ordering::Relaxed) % 0xFFF + 1)
}

/// Upload `png` as image `id` with a virtual placement `cols`×`rows` cells
/// big. `q=2` keeps the terminal from replying, since we never read stdin.
pub fn transmit(id: u32, png: &[u8], cols: usize, rows: usize) -> String {
    let data = STANDARD.encode(png);
    let chunks: Vec<&str> = data
        .as_bytes()
        .chunks(CHUNK)
        .map(|c| std::str::from_utf8(c).unwrap_or_default())
        .collect();

    let mut out = String::with_capacity(data.len() + chunks.len() * 32);
    for (i, chunk) in chunks.iter().enumerate() {
        let more = u8::from(i + 1 < chunks.len());
        if i == 0 {
            let _ = write!(
                out,
                "\x1b_Ga=T,U=1,C=1,f=100,q=2,i={id},c={cols},r={rows},m={more};{chunk}\x1b\\"
            );
        } else {
            let _ = write!(out, "\x1b_Gq=2,m={more};{chunk}\x1b\\");
        }
    }
    out
}

/// Delete image `id` and free its data.
pub fn delete(id: u32) -> String {
    format!("\x1b_Ga=d,d=I,q=2,i={id}\x1b\\")
}

/// The text cells that show image `id`, one line per row.
#[expect(clippy::cast_possible_truncation)]
pub fn placeholder_lines(id: u32, cols: usize, rows: usize) -> Vec<String> {
    let color = Color((id >> 16) as u8, (id >> 8) as u8, id as u8).fg();
    (0..rows.min(DIACRITICS.len()))
        .map(|row| {
            let mut line = color.clone();
            for &col in DIACRITICS.iter().take(cols) {
                line.push(PLACEHOLDER);
                line.push(DIACRITICS[row]);
                line.push(col);
            }
            line += RESET;
            line
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr as _;

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| {
            vars.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| (*v).to_string())
        }
    }

    #[test]
    fn detects_kitty_capable_terminals() {
        assert!(supports_kitty(env(&[("TERM_PROGRAM", "ghostty")])));
        assert!(supports_kitty(env(&[("TERM", "xterm-kitty")])));
        assert!(supports_kitty(env(&[("KITTY_WINDOW_ID", "1")])));
        assert!(!supports_kitty(env(&[("TERM_PROGRAM", "Apple_Terminal")])));
        assert!(!supports_kitty(env(&[("TERM_PROGRAM", "WezTerm")])));
        // An inherited KITTY_WINDOW_ID in another terminal doesn't count.
        assert!(!supports_kitty(env(&[
            ("KITTY_WINDOW_ID", "1"),
            ("TERM_PROGRAM", "vscode")
        ])));
    }

    #[test]
    fn never_inside_multiplexers() {
        assert!(!supports_kitty(env(&[
            ("TERM_PROGRAM", "ghostty"),
            ("TMUX", "/tmp/x")
        ])));
        assert!(!supports_kitty(env(&[
            ("TERM", "screen-256color"),
            ("KITTY_WINDOW_ID", "1")
        ])));
    }

    #[test]
    fn placeholders_are_one_cell_each() {
        let lines = placeholder_lines(0x00AB_CDEF, 16, 8);
        assert_eq!(lines.len(), 8);
        for line in &lines {
            let text = anstream::adapter::strip_str(line).to_string();
            assert_eq!(text.width(), 16, "{text:?}");
        }
        assert!(lines[0].starts_with("\x1b[38;2;171;205;239m"));
        assert!(lines[3].contains(&format!("{PLACEHOLDER}{}{}", DIACRITICS[3], DIACRITICS[5])));
    }

    #[test]
    fn transmit_chunks_and_stays_quiet() {
        let png = vec![7u8; 10_000]; // 13_336 base64 chars → 4 chunks
        let out = transmit(42, &png, 16, 8);
        let commands: Vec<&str> = out.split("\x1b\\").filter(|s| !s.is_empty()).collect();
        assert_eq!(commands.len(), 4);
        assert!(commands[0].starts_with("\x1b_Ga=T,U=1,C=1,f=100,q=2,i=42,c=16,r=8,m=1;"));
        assert!(commands[1].starts_with("\x1b_Gq=2,m=1;"));
        assert!(commands[3].starts_with("\x1b_Gq=2,m=0;"));
        assert!(commands.iter().all(|c| c.contains("q=2")));
    }

    #[test]
    fn image_ids_are_distinct_and_fit_a_colour() {
        let a = next_image_id();
        let b = next_image_id();
        assert_ne!(a, b);
        assert!(a > 0 && a < 1 << 24 && b < 1 << 24);
    }
}
