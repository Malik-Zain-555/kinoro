# Swoop Player: design

Its own program and repository, next to Swoop (2026-12-14).

## Why
After a download nobody should need another app. It has to feel faster than Windows Media Player.

## Goals
- Plays video and music. Windows 10 and 11 first.
- All of our code is Rust. The graphics chip decodes the picture through Windows (Media Foundation, Direct3D 11). Files Windows
  cannot open go through the ffmpeg that Swoop already has.
- Opening: Play on a finished download in Swoop, dropping files or folders, "Open with".
- Video: instant seeking with preview pictures, 0.25x to 4x with unchanged pitch, frame step, A-B repeat, subtitle and dub
  switching, subtitle size and delay, screenshots, mini player, full screen, resume where you stopped.
- Music: library by artist and album, search, covers, queue, playlists, shuffle, repeat, gapless, equalizer, even volume, lyrics,
  sleep timer, media keys, playing on while the window is closed.
- Done only when measured against Windows Media Player on the same PC: time to open, seek, processor, memory.

## Not now
- Offline English subtitles: the next project, with its own design. It needs a speed test of several models first.
- macOS and Linux: Swoop keeps opening the system's player there.
- Picked for later: 1 subtitles in other languages, 7 play while downloading, 8 skip sponsors, 17 smart playlists,
  18 follow channels, 21 find duplicates, 22 send files to the phone.

## It fails if
- Swoop's own window gets more complicated, 4K stutters, or a file that plays elsewhere shows only an error.

## Approaches
1. **Rust code, decoding by the graphics chip through Windows (picked).** Smooth 4K, little battery.
2. Every decoder in Rust: software only, 4K would stutter, no VP9 decoder found.

Where it lives: inside Swoop (one install, but a heavier and busier Swoop) or **its own program** (picked: starts with nothing
but the player, Swoop stays simple; costs a second file to ship).
