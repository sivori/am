<!--
SPDX-FileCopyrightText: 2025 Ryan Cao <hello@ryanccn.dev>

SPDX-License-Identifier: GPL-3.0-or-later
--->

# `am`

A beautiful and feature-packed Apple Music CLI, written in [Rust](https://www.rust-lang.org/).

## Installation

> [!NOTE]
> This is a fork of [ryanccn/am](https://github.com/ryanccn/am) that adds album art and animated bars to `am now --watch`. The crates.io package, the flake and the release downloads below are upstream's and do not include them. To get this fork, build it from source:
>
> ```bash
> cargo install --locked --git https://github.com/sivori/am
> ```

### Cargo

You can install `am` with `cargo install` or `cargo binstall` from crates.io.

```bash
cargo binstall am
```

### Nix

This GitHub repository contains a flake. Add `github:ryanccn/am` to your flake inputs:

```nix
{
  am = {
    url = "github:ryanccn/am";
    inputs.nixpkgs.follows = "nixpkgs";
  }
}
```

Then, use the overlay from `overlays.default` and add `am` to your packages. Alternatively, you can use `packages.{default,am}` directly.

### Manual download

Download the [`aarch64`](https://github.com/ryanccn/am/releases/latest/download/am-aarch64-apple-darwin) (Apple Silicon) or the [`x86_64`](https://github.com/ryanccn/am/releases/latest/download/am-x86_64-apple-darwin) (Intel) version of the binary.

Dequarantine them with `xattr -d com.apple.quarantine <path>` and make them executable with `chmod +x <path>`.

## Features

- Beautiful now playing display, with album art and animated bars in watch mode
- Playback controls (play, pause, toggle, resume, back, forward, next, previous)
- Song.link generation
- Discord rich presence
- Launch agent installation
- Shell completions

## Watch mode visuals

`am now --watch` shows the current track's album art beside the track info, plus a row of animated bars tinted with colours from the cover. The art comes straight from Music.app, so it needs no network access.

The bars are decorative: they move while music plays and settle when it pauses, but they are not an audio spectrum.

- `--no-art` hides the album art
- `--no-bars` hides the bars
- `--art-style <auto|kitty|blocks>` chooses how the art is drawn

In kitty and Ghostty the art is the real cover image at full resolution, through the kitty graphics protocol's Unicode placeholders. Elsewhere, and inside tmux or screen, it is drawn with coloured half-block characters. `auto` (the default) picks by terminal; pass `kitty` to force images in another terminal that supports Unicode placeholders.

Both need a terminal with 24-bit colour. When colour is unavailable (for example, when output is piped), watch mode falls back to the plain layout.

## Discord presence launch agent

Through a macOS launch agent, the Discord rich presence can be made to run in the background as long as you are logged in.

### Standard installation

You can install the Discord presence as a launch agent by running `am discord install`. Note that this depends on the executable/symlink staying in the same place; if it moves to a different place, run the command again.

The `am` process running in the launch agent will log to `~/Library/Logs/am-discord.log`.

You can uninstall the launch agent with `am discord uninstall`.

### Home Manager

This repository's flake also provides a Home Manager module at `homeModules.am-discord`. This module exposes a service `am-discord` that you can enable.

```nix
{
  services.am-discord = {
    enable = true;
    # logFile = "${config.xdg.cacheHome}/am-discord.log";
  }
}
```

## Thanks to...

- [Raycast's Apple Music extension](https://github.com/raycast/extensions/tree/main/extensions/music) for a helpful reference of Apple Music's AppleScript interface usage
- [sardonicism-04/discord-rich-presence](https://github.com/sardonicism-04/discord-rich-presence) for the original Rust crate for connecting to Discord
- [caarlos0/discord-applemusic-rich-presence](https://github.com/caarlos0/discord-applemusic-rich-presence) for inspiring the Discord presence part of this CLI
- [@ajaxm](https://github.com/ajaxm) for ceding ownership of the `am` package on crates.io

## License

GPLv3
