// SPDX-FileCopyrightText: 2026 sivori
//
// SPDX-License-Identifier: GPL-3.0-or-later

use eyre::{Result, bail, eyre};

use super::{tell, tell_raw};

/// Raw image bytes (PNG or JPEG) of the current track's first artwork,
/// read straight from Music.app — no network or catalog lookup involved.
pub async fn get_current_artwork() -> Result<Option<Vec<u8>>> {
    let raw = tell_raw(&[
        r#"tell application "Music""#,
        r#"if (count of artworks of current track) is 0 then return """#,
        r"return raw data of artwork 1 of current track",
        r"end tell",
    ])
    .await?;

    if raw.is_empty() {
        return Ok(None);
    }

    parse_data_literal(&raw).map(Some)
}

/// Database ID of the current track, used to discard artwork that was
/// fetched while the track changed underneath us.
pub async fn get_current_track_id() -> Result<String> {
    tell("database id of current track").await
}

/// `osascript` prints binary data as `«data XXXX<hex>»`, where `XXXX` is a
/// four-character type code (e.g. `tdta`) followed by the bytes in hex.
pub fn parse_data_literal(s: &str) -> Result<Vec<u8>> {
    let inner = s
        .trim()
        .strip_prefix("«data ")
        .and_then(|s| s.strip_suffix('»'))
        .ok_or_else(|| eyre!("unexpected artwork data format"))?;

    let hex = inner
        .get(4..)
        .ok_or_else(|| eyre!("artwork data is missing its type code"))?;

    decode_hex(hex)
}

fn decode_hex(hex: &str) -> Result<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        bail!("artwork data has an odd number of hex digits");
    }

    hex.as_bytes()
        .chunks_exact(2)
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect()
}

fn nibble(b: u8) -> Result<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => bail!("artwork data contains a non-hex character"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_png_data_literal() {
        let bytes = parse_data_literal("«data tdta89504E470D0A1A0A»").unwrap();
        assert_eq!(bytes, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    }

    #[test]
    fn accepts_lowercase_hex_and_surrounding_whitespace() {
        assert_eq!(
            parse_data_literal("  «data JPEGffd8»\n").unwrap(),
            [0xFF, 0xD8]
        );
    }

    #[test]
    fn rejects_malformed_literals() {
        assert!(parse_data_literal("missing value").is_err());
        assert!(parse_data_literal("«data tdta123»").is_err());
        assert!(parse_data_literal("«data tdtaZZ»").is_err());
        assert!(parse_data_literal("«data td»").is_err());
    }
}
