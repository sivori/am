// SPDX-FileCopyrightText: 2025 Ryan Cao <hello@ryanccn.dev>
// SPDX-FileCopyrightText: 2026 sivori
//
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::{
    format,
    music::{self, PlayerState, Playlist, Track},
    visual::{
        Artwork, Bars, Palette,
        art::{ART_COLS, ART_ROWS},
    },
};

use anstream::ColorChoice;
use clap::Parser;
use crossterm::{cursor, execute, queue, terminal};
use eyre::{Result, eyre};
use owo_colors::OwoColorize as _;
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use std::{
    io::{Write as _, stdout},
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, watch},
    task,
    time::MissedTickBehavior,
};

#[derive(Parser, Debug)]
#[expect(clippy::struct_excessive_bools, reason = "independent CLI flags")]
pub struct NowOptions {
    /// Show an keyboard-interactive, full-screen terminal UI
    #[arg(short, long)]
    pub watch: bool,

    /// Disable Nerd Font symbols
    #[arg(long)]
    pub no_nerd_fonts: bool,

    /// Playback progress bar width
    #[arg(long)]
    pub bar_width: Option<i32>,

    /// Hide album art in watch mode
    #[arg(long)]
    pub no_art: bool,

    /// Hide the animated bars in watch mode
    #[arg(long)]
    pub no_bars: bool,
}

/// Height of the bar animation, in terminal rows.
const BAR_ROWS: usize = 3;
/// Never draw more bars than this, however wide the terminal is.
const MAX_BARS: usize = 32;
/// Space between the art and the text column.
const ART_GAP: usize = 2;
/// Below this text width, drop the art rather than squeeze the text.
const MIN_TEXT_WIDTH: usize = 24;
/// ~12 fps: smooth enough for the bars, cheap enough to not matter.
const FRAME_INTERVAL: Duration = Duration::from_millis(83);

/// Which visuals are on. `None` in `PlaybackState` means the plain,
/// original layout (one-shot mode, `--no-art --no-bars`, or no colour).
#[derive(Debug, Clone, Copy)]
struct Visuals {
    art: bool,
    bars: bool,
}

impl Visuals {
    fn detect(options: &NowOptions) -> Option<Self> {
        if !options.watch || (options.no_art && options.no_bars) {
            return None;
        }

        // Without colour (piped, NO_COLOR, dumb terminal) the art would
        // degrade to a solid block of `▀`, so fall back to plain output.
        if anstream::AutoStream::choice(&stdout()) == ColorChoice::Never {
            return None;
        }

        Some(Self {
            art: !options.no_art,
            bars: !options.no_bars,
        })
    }
}

#[derive(Debug, Clone)]
struct PlaybackState {
    state: PlayerState,
    position: Option<f64>,
    track: Option<Track>,
    playlist: Option<Playlist>,
    mystery_counter: i64,

    visuals: Option<Visuals>,
    artwork: Option<Artwork>,
    /// Artwork for the current track has been requested but hasn't arrived;
    /// its space stays reserved so the text doesn't jump when it lands.
    artwork_pending: bool,
    bars: Bars,
    last_frame: Option<Instant>,
    /// Lines printed by the previous frame, so the next one can move back
    /// over exactly that many.
    frame_height: usize,
}

#[derive(Debug)]
enum PlaybackStateDelta {
    State(PlayerState),
    Position(Option<f64>),
    PositionTick,
    TrackIDRequestMoreInfo(String),
    Track(Option<Track>),
    Playlist(Option<Playlist>),
    /// Artwork for the track with this database ID (`None`: it has none, or
    /// it couldn't be read).
    Artwork(String, Option<Artwork>),
    Render,
}

async fn update_state(
    tx: &mpsc::Sender<PlaybackStateDelta>,
    rx_request_track: &mut mpsc::Receiver<bool>,
    fetch_art: bool,
) -> Result<()> {
    let player_state = music::tell("player state").await?.parse::<PlayerState>()?;

    tx.send(PlaybackStateDelta::State(player_state)).await?;

    if player_state != PlayerState::Stopped {
        let time_start = Instant::now();

        let data = music::tell_raw(&[
            r#"set output to """#,
            r#"tell application "Music""#,
            r"set track_id to database id of current track",
            r"set player_position to player position",
            r#"set output to "" & track_id & "\n" & player_position"#,
            r"end tell",
            r"return output",
        ])
        .await?;

        let time_latency = time_start.elapsed().as_secs_f64();

        let mut data = data.split('\n');

        let track_id = data
            .next()
            .ok_or_else(|| eyre!("Could not obtain track ID"))?
            .to_owned();
        let player_position = data
            .next()
            .ok_or_else(|| eyre!("Could not obtain player position"))?
            .to_owned();

        let playlist_name = music::tell("name of current playlist")
            .await
            .ok()
            .map(|s| s.trim().to_owned());

        let player_position = player_position
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .map(|p| p + time_latency);

        tx.send(PlaybackStateDelta::Position(player_position))
            .await?;

        tx.send(PlaybackStateDelta::TrackIDRequestMoreInfo(track_id.clone()))
            .await?;
        let retrieve_track_data = rx_request_track.recv().await.unwrap();

        if retrieve_track_data {
            let track = music::get_current_track().await?;
            let new_track_id = track.as_ref().map(|t| t.id.clone());

            tx.send(PlaybackStateDelta::Track(track)).await?;

            if fetch_art && let Some(id) = new_track_id {
                spawn_artwork_fetch(tx.clone(), id);
            }
        }

        if let Some(playlist_name) = playlist_name {
            let playlist_duration = music::tell("get {duration} of current playlist")
                .await?
                .parse::<i32>()?;

            tx.send(PlaybackStateDelta::Playlist(Some(Playlist {
                name: playlist_name.clone(),
                duration: playlist_duration,
            })))
            .await?;
        } else {
            tx.send(PlaybackStateDelta::Playlist(None)).await?;
        }
    }

    tx.send(PlaybackStateDelta::Render).await?;

    Ok(())
}

/// Read and decode the cover off the state loop, so a slow read never
/// stalls the 5-second poll. Failures just mean "no art".
fn spawn_artwork_fetch(tx: mpsc::Sender<PlaybackStateDelta>, track_id: String) {
    task::spawn(async move {
        let artwork = fetch_artwork(&track_id).await.ok().flatten();
        let _ = tx
            .send(PlaybackStateDelta::Artwork(track_id, artwork))
            .await;
    });
}

async fn fetch_artwork(track_id: &str) -> Result<Option<Artwork>> {
    let Some(bytes) = music::get_current_artwork().await? else {
        return Ok(None);
    };

    // The track may have changed while we were reading; don't paint the
    // wrong cover. The next poll notices the new track and fetches again.
    if music::get_current_track_id().await? != track_id {
        return Ok(None);
    }

    let artwork = task::spawn_blocking(move || Artwork::from_bytes(&bytes)).await??;

    Ok(Some(artwork))
}

const BAR_CHAR: &str = "━";
#[expect(clippy::cast_possible_truncation, clippy::cast_lossless)]
fn make_bar(n: f64, width: Option<i32>) -> Result<String> {
    let width = width.unwrap_or(30);
    // Position is extrapolated between polls and can briefly overshoot the
    // track's end; clamp so the split below never goes negative.
    let n = if n.is_finite() {
        n.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let part_one = (n * (width as f64)).floor() as i32;
    let part_two = width - part_one;

    let mut ret = String::new();
    ret += &BAR_CHAR.repeat(part_one.try_into()?);
    ret += &BAR_CHAR.dimmed().to_string().repeat(part_two.try_into()?);

    Ok(ret)
}

fn state_label(data: &PlaybackState, options: &NowOptions) -> String {
    if options.no_nerd_fonts {
        data.state.to_string()
    } else {
        data.state.to_icon()
    }
}

/// The original layout: name, progress, artist · album, playlist.
#[expect(clippy::cast_possible_truncation)]
fn plain_frame(data: &PlaybackState, options: &NowOptions) -> Result<Vec<String>> {
    if data.state == PlayerState::Stopped {
        return Ok(vec![format!("Playback is {}", data.state.red())]);
    }

    let (Some(position), Some(track)) = (data.position, &data.track) else {
        return Ok(Vec::new());
    };

    let mut lines = vec![
        track.name.bold().to_string(),
        format!(
            "{} {} {} {}",
            state_label(data, options),
            format::format_duration(position as i32, false),
            make_bar(position / track.duration, options.bar_width)?,
            format::format_duration(track.duration as i32, true),
        ),
        format!("{} · {}", track.artist.blue(), track.album.magenta()),
    ];

    if let Some(playlist) = &data.playlist {
        lines.push(
            format!(
                "Playlist: {} ({})",
                playlist.name,
                format::format_duration_plain(playlist.duration)
            )
            .dimmed()
            .to_string(),
        );
    }

    Ok(lines)
}

/// Column widths for one visual frame.
#[derive(Debug, PartialEq, Eq)]
struct Layout {
    /// Reserve the art column (art may still be loading).
    art: bool,
    text_width: usize,
    bar_count: usize,
}

impl Layout {
    fn new(term_width: usize, visuals: Visuals, art_available: bool) -> Self {
        // Leave the last column empty: printing into it makes some terminals
        // wrap, which would throw off the line count used to redraw.
        let usable = term_width.saturating_sub(1);

        let art = visuals.art && art_available && usable >= ART_COLS + ART_GAP + MIN_TEXT_WIDTH;

        let text_width = if art {
            usable - ART_COLS - ART_GAP
        } else {
            usable
        };

        let bar_count = if visuals.bars {
            text_width.div_ceil(2).min(MAX_BARS)
        } else {
            0
        };

        Self {
            art,
            text_width,
            bar_count,
        }
    }
}

/// Cut `s` to at most `max` terminal columns, ending in `…` if shortened.
fn truncate(s: &str, max: usize) -> String {
    if s.width() <= max {
        return s.to_owned();
    }
    if max == 0 {
        return String::new();
    }

    let mut out = String::new();
    let mut width = 0;
    for c in s.chars() {
        let w = c.width().unwrap_or(0);
        if width + w > max - 1 {
            break;
        }
        out.push(c);
        width += w;
    }
    out.push('…');
    out
}

fn visible_width(s: &str) -> usize {
    anstream::adapter::strip_str(s).to_string().width()
}

fn artist_album(artist: &str, album: &str, width: usize) -> String {
    const SEP: usize = 3; // " · "

    // Give the artist what's left after the album, but at least 3/5 of the
    // line so a long album title can't squeeze it out entirely.
    let artist_budget = width.saturating_sub(album.width() + SEP).max(width * 3 / 5);
    let artist = truncate(artist, artist_budget);

    let album_budget = width.saturating_sub(artist.width() + SEP);
    if album_budget < 2 {
        return artist.blue().to_string();
    }

    format!(
        "{} · {}",
        artist.blue(),
        truncate(album, album_budget).magenta()
    )
}

#[expect(clippy::cast_possible_truncation)]
fn progress_line(
    data: &PlaybackState,
    options: &NowOptions,
    position: f64,
    track: &Track,
    width: usize,
) -> Result<String> {
    let label = state_label(data, options);
    let elapsed = format::format_duration(position as i32, false);
    let total = format::format_duration(track.duration as i32, true);

    let fixed = label.width() + visible_width(&elapsed) + visible_width(&total) + 3;
    let room = width.saturating_sub(fixed);
    let requested = options
        .bar_width
        .and_then(|w| usize::try_from(w).ok())
        .unwrap_or(30);
    let bar_width = requested.min(room);

    if bar_width < 4 {
        return Ok(format!("{label} {elapsed} {total}"));
    }

    let bar = make_bar(position / track.duration, i32::try_from(bar_width).ok())?;
    Ok(format!("{label} {elapsed} {bar} {total}"))
}

/// Art on the left; name, artist · album, progress, playlist and the bars on
/// the right. Every line is kept within the terminal width so nothing wraps.
fn visual_frame(
    data: &PlaybackState,
    options: &NowOptions,
    layout: &Layout,
) -> Result<Vec<String>> {
    if data.state == PlayerState::Stopped {
        return Ok(vec![format!("Playback is {}", data.state.red())]);
    }

    let (Some(position), Some(track)) = (data.position, &data.track) else {
        return Ok(Vec::new());
    };

    let w = layout.text_width;

    let mut text = vec![
        truncate(&track.name, w).bold().to_string(),
        artist_album(&track.artist, &track.album, w),
        progress_line(data, options, position, track, w)?,
        data.playlist.as_ref().map_or_else(String::new, |playlist| {
            let plain = format!(
                "Playlist: {} ({})",
                playlist.name,
                format::format_duration_plain(playlist.duration)
            );
            truncate(&plain, w).dimmed().to_string()
        }),
    ];

    if layout.bar_count > 0 {
        let palette = data
            .artwork
            .as_ref()
            .map_or(Palette::DEFAULT, |art| art.palette);

        text.push(String::new());
        text.extend(data.bars.render(BAR_ROWS, palette));
    }

    if !layout.art {
        return Ok(text);
    }

    let blank_art = " ".repeat(ART_COLS);
    let gap = " ".repeat(ART_GAP);
    let height = text.len().max(ART_ROWS);

    Ok((0..height)
        .map(|row| {
            let art = data
                .artwork
                .as_ref()
                .and_then(|art| art.lines.get(row))
                .unwrap_or(&blank_art);
            let right = text.get(row).map_or("", String::as_str);
            format!("{art}{gap}{right}")
        })
        .collect())
}

fn update_display(data: &mut PlaybackState, options: &NowOptions) -> Result<()> {
    let lines = if let Some(visuals) = data.visuals {
        let width = terminal::size().map_or(80, |(w, _)| usize::from(w));
        let layout = Layout::new(
            width,
            visuals,
            data.artwork.is_some() || data.artwork_pending,
        );

        let now = Instant::now();
        let dt = data
            .last_frame
            .map_or(0.0, |last| now.duration_since(last).as_secs_f64());
        data.last_frame = Some(now);
        data.bars
            .advance(dt, data.state == PlayerState::Playing, layout.bar_count);

        visual_frame(data, options, &layout)?
    } else {
        plain_frame(data, options)?
    };

    data.frame_height = write_frame(&lines, data.frame_height, options.watch)?;

    Ok(())
}

/// Write a whole frame in one go. In watch mode, first move back over the
/// previous frame and clear it, all inside a synchronized update so the
/// terminal paints the result at once instead of flickering.
fn write_frame(lines: &[String], previous_height: usize, watch: bool) -> Result<usize> {
    let mut raw = stdout().lock();

    if watch {
        queue!(raw, terminal::BeginSynchronizedUpdate)?;

        // Relative movement survives the terminal scrolling, unlike a saved
        // absolute cursor position.
        match u16::try_from(previous_height) {
            Ok(n) if n > 0 => queue!(raw, cursor::MoveToPreviousLine(n))?,
            _ => queue!(raw, cursor::MoveToColumn(0))?,
        }

        queue!(raw, terminal::Clear(terminal::ClearType::FromCursorDown))?;
    }

    {
        let mut out = anstream::AutoStream::auto(&mut raw);
        for line in lines {
            writeln!(out, "{line}")?;
        }
    }

    if watch {
        queue!(raw, terminal::EndSynchronizedUpdate)?;
    }

    raw.flush()?;

    Ok(lines.len())
}

async fn receive_delta(
    data: &mut PlaybackState,
    delta: &PlaybackStateDelta,
    options: &NowOptions,
    tx_request_track: &mpsc::Sender<bool>,
) -> Result<()> {
    match delta {
        PlaybackStateDelta::State(state) => {
            data.state = *state;
            data.mystery_counter += 1;
        }

        PlaybackStateDelta::Track(track) => {
            let old_id = data.track.as_ref().map(|t| &t.id);
            let new_id = track.as_ref().map(|t| &t.id);

            if old_id != new_id {
                data.artwork = None;
                data.artwork_pending = new_id.is_some() && data.visuals.is_some_and(|v| v.art);

                if let Some(id) = new_id {
                    data.bars.reseed(id);
                }
            }

            data.track.clone_from(track);
            data.mystery_counter += 1;
        }

        PlaybackStateDelta::Artwork(id, artwork) => {
            // Ignore covers for a track we've already moved past.
            if data.track.as_ref().is_some_and(|t| t.id == *id) {
                data.artwork.clone_from(artwork);
                data.artwork_pending = false;
            }
        }

        PlaybackStateDelta::Playlist(playlist) => {
            data.playlist.clone_from(playlist);
            data.mystery_counter += 1;
        }

        PlaybackStateDelta::Position(position) => {
            data.position = *position;
            data.mystery_counter += 1;
        }

        PlaybackStateDelta::PositionTick => {
            if data.state == PlayerState::Playing
                && let Some(position) = data.position
            {
                data.position = Some(position + 0.25);
            }
        }

        PlaybackStateDelta::TrackIDRequestMoreInfo(id) => {
            if let Some(track) = &data.track {
                tx_request_track.send(track.id != *id).await.unwrap();
            } else {
                tx_request_track.send(true).await.unwrap();
            }
        }

        PlaybackStateDelta::Render => {
            if options.watch || data.mystery_counter >= 4 {
                update_display(data, options)?;
            }
        }
    }

    Ok(())
}

pub async fn now(options: NowOptions) -> Result<()> {
    let watch = options.watch;
    let visuals = Visuals::detect(&options);
    let fetch_art = visuals.is_some_and(|v| v.art);

    if watch {
        execute!(stdout(), cursor::Hide)?;
    }

    let (tx, mut rx) = mpsc::channel::<PlaybackStateDelta>(20);
    let (tx_request_track, mut rx_request_track) = mpsc::channel::<bool>(20);

    let (shutdown_tx, shutdown_rx) = watch::channel(());

    let mut tasks = task::JoinSet::<Result<()>>::new();

    tasks.spawn({
        let tx = tx.clone();
        let mut shutdown_rx = shutdown_rx.clone();

        async move {
            let mut intvl = tokio::time::interval(Duration::from_secs(5));

            loop {
                tokio::select! {
                    _ = intvl.tick() => update_state(&tx, &mut rx_request_track, fetch_art).await?,
                    _ = shutdown_rx.changed() => break,
                }
            }

            Ok(())
        }
    });

    tasks.spawn({
        let mut shutdown_rx = shutdown_rx.clone();
        let tx = tx.clone();

        async move {
            let mut intvl = tokio::time::interval(Duration::from_millis(250));

            loop {
                tokio::select! {
                    _ = intvl.tick() => {
                        tx.send(PlaybackStateDelta::PositionTick).await?;
                        // With visuals on, the frame ticker below drives rendering.
                        if visuals.is_none() {
                            tx.send(PlaybackStateDelta::Render).await?;
                        }
                    }
                    _ = shutdown_rx.changed() => break,
                }
            }

            Ok(())
        }
    });

    if visuals.is_some() {
        tasks.spawn({
            let mut shutdown_rx = shutdown_rx.clone();
            let tx = tx.clone();

            async move {
                let mut intvl = tokio::time::interval(FRAME_INTERVAL);
                intvl.set_missed_tick_behavior(MissedTickBehavior::Skip);

                loop {
                    tokio::select! {
                        _ = intvl.tick() => tx.send(PlaybackStateDelta::Render).await?,
                        _ = shutdown_rx.changed() => break,
                    }
                }

                Ok(())
            }
        });
    }

    // Shut down cleanly on Ctrl-C so the cursor gets shown again below.
    tasks.spawn({
        let mut shutdown_rx = shutdown_rx.clone();
        let shutdown_tx = shutdown_tx.clone();

        async move {
            tokio::select! {
                result = tokio::signal::ctrl_c() => {
                    result?;
                    let _ = shutdown_tx.send(());
                }
                _ = shutdown_rx.changed() => {}
            }

            Ok(())
        }
    });

    tasks.spawn({
        let mut shutdown_rx = shutdown_rx.clone();
        let shutdown_tx = shutdown_tx.clone();

        async move {
            let mut local_state = PlaybackState {
                state: PlayerState::Unknown,
                playlist: None,
                position: None,
                track: None,
                mystery_counter: 0,
                visuals,
                artwork: None,
                artwork_pending: false,
                bars: Bars::default(),
                last_frame: None,
                frame_height: 0,
            };

            loop {
                tokio::select! {
                    delta = rx.recv() => {
                        if let Some(delta) = delta {
                            receive_delta(&mut local_state, &delta, &options, &tx_request_track).await?;

                            if let PlaybackStateDelta::Render = delta
                                && !options.watch
                                && local_state.mystery_counter >= 4 {
                                    let _ = shutdown_tx.send(());
                                }
                        }
                    }
                    _ = shutdown_rx.changed() => break,
                };
            }

            Ok(())
        }
    });

    let _ = tasks
        .join_all()
        .await
        .into_iter()
        .collect::<Result<Vec<_>>>();

    if watch {
        execute!(stdout(), cursor::Show)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: Visuals = Visuals {
        art: true,
        bars: true,
    };

    fn strip(s: &str) -> String {
        anstream::adapter::strip_str(s).to_string()
    }

    fn options() -> NowOptions {
        NowOptions {
            watch: true,
            no_nerd_fonts: true,
            bar_width: None,
            no_art: false,
            no_bars: false,
        }
    }

    fn playing_state(name: &str) -> PlaybackState {
        PlaybackState {
            state: PlayerState::Playing,
            position: Some(102.0),
            track: Some(Track {
                id: "ABC".into(),
                name: name.into(),
                album: "A Night at the Opera".into(),
                artist: "Queen".into(),
                duration: 355.0,
            }),
            playlist: Some(Playlist {
                name: "Classics".into(),
                duration: 8040,
            }),
            mystery_counter: 4,
            visuals: Some(BOTH),
            artwork: None,
            artwork_pending: true,
            bars: Bars::new("ABC"),
            last_frame: None,
            frame_height: 0,
        }
    }

    #[test]
    fn layout_reserves_art_only_when_it_fits() {
        assert_eq!(
            Layout::new(80, BOTH, true),
            Layout {
                art: true,
                text_width: 79 - ART_COLS - ART_GAP,
                bar_count: 31,
            }
        );
        // Too narrow for art + a readable text column: art is dropped.
        assert!(!Layout::new(ART_COLS + ART_GAP + MIN_TEXT_WIDTH, BOTH, true).art);
        assert!(!Layout::new(200, BOTH, false).art);
        assert_eq!(Layout::new(200, BOTH, false).bar_count, MAX_BARS);
        assert_eq!(
            Layout::new(
                80,
                Visuals {
                    art: true,
                    bars: false
                },
                true
            )
            .bar_count,
            0
        );
    }

    #[test]
    fn truncate_respects_display_width() {
        assert_eq!(truncate("short", 10), "short");
        assert_eq!(truncate("Bohemian Rhapsody", 8), "Bohemia…");
        // Wide (CJK) characters count as two columns.
        assert_eq!(truncate("東京事変の歌", 5), "東京…");
        assert_eq!(truncate("東京事変の歌", 5).width(), 5);
        assert_eq!(truncate("anything", 0), "");
    }

    #[test]
    fn artist_album_fits_width() {
        for width in [10, 20, 30, 60] {
            let line = artist_album(
                "Tom Petty & The Heartbreakers",
                "Let Me Up (I've Had Enough)",
                width,
            );
            assert!(strip(&line).width() <= width, "{width}: {}", strip(&line));
        }
        assert_eq!(strip(&artist_album("Queen", "Jazz", 40)), "Queen · Jazz");
    }

    #[test]
    fn visual_frame_has_art_column_and_never_overflows() {
        for width in [40usize, 60, 80, 120] {
            let mut data = playing_state(&"Very Long Song Title ".repeat(8));
            let layout = Layout::new(width, BOTH, true);
            data.bars.advance(0.5, true, layout.bar_count);

            let lines = visual_frame(&data, &options(), &layout).unwrap();
            assert_eq!(lines.len(), ART_ROWS);
            for line in &lines {
                let w = strip(line).width();
                assert!(
                    w < width,
                    "width {width}: line is {w} cols: {}",
                    strip(line)
                );
            }
        }
    }

    #[test]
    fn visual_frame_text_order() {
        let data = playing_state("Bohemian Rhapsody");
        let layout = Layout::new(100, BOTH, true);
        let lines: Vec<String> = visual_frame(&data, &options(), &layout)
            .unwrap()
            .iter()
            .map(|l| strip(l))
            .collect();

        let right = |row: usize| lines[row][ART_COLS + ART_GAP..].to_owned();
        assert_eq!(right(0), "Bohemian Rhapsody");
        assert_eq!(right(1), "Queen · A Night at the Opera");
        assert!(right(2).starts_with("playing 1m42s "));
        assert_eq!(right(3), "Playlist: Classics (2h14m0s)");
        assert_eq!(right(4), "");
    }

    #[test]
    fn stopped_shows_message_only() {
        let mut data = playing_state("x");
        data.state = PlayerState::Stopped;
        let layout = Layout::new(80, BOTH, true);
        let lines = visual_frame(&data, &options(), &layout).unwrap();
        assert_eq!(
            lines.iter().map(|l| strip(l)).collect::<Vec<_>>(),
            ["Playback is stopped"]
        );
    }

    #[test]
    fn make_bar_clamps_overshoot() {
        let bar = strip(&make_bar(1.3, Some(10)).unwrap());
        assert_eq!(bar.chars().count(), 10);
        assert_eq!(
            strip(&make_bar(f64::NAN, Some(4)).unwrap()).chars().count(),
            4
        );
    }
}
