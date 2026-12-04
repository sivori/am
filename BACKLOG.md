<!--
SPDX-FileCopyrightText: 2026 sivori

SPDX-License-Identifier: GPL-3.0-or-later
-->

# Backlog

## Now

## Next
- [ ] Review and merge the open Dependabot PRs (#1 cargo, #2 actions)
- [ ] Merge upstream (`git fetch upstream`) now and then; keep the fork's diff small
- [ ] Point `homepage`/`repository` in Cargo.toml at this fork if it ever ships its own builds

## Someday
- [ ] Kitty art inside tmux when `allow-passthrough` is on (wrap the escapes in `\ePtmux;`); it falls back to blocks today @idea
- [ ] iTerm2 inline images as another `--art-style` @idea
- [ ] Covers bigger than 16×16 cells need more of kitty's row/column diacritics (`DIACRITICS` holds 16) @idea

## Done
- [x] 2026-12-03 Watch mode: album art, animated bars, full-resolution kitty covers
- [x] 2026-12-03 Releases no longer run `cargo publish` (the crate is upstream's)
