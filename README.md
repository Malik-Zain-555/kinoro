<img src="packaging/icon.png" width="96" align="right" alt="">

# Swoop Player

A fast video and music player for Windows, written in Rust. The companion of [Swoop](https://github.com/Malik-Zain-555/swoop), which downloads videos.

[![Version](https://img.shields.io/github/v/release/Malik-Zain-555/swoop-player?label=version&color=ff8f55)](https://github.com/Malik-Zain-555/swoop-player/releases/latest)
[![Downloads](https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2FMalik-Zain-555%2Fswoop-player%2Fstats%2Fdownloads.json)](https://malik-zain-555.github.io/swoop-player/#numbers)
[![Users today](https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2FMalik-Zain-555%2Fswoop-player%2Fstats%2Ftoday.json)](https://malik-zain-555.github.io/swoop-player/#numbers)
[![Users this month](https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2FMalik-Zain-555%2Fswoop-player%2Fstats%2Fmonth.json)](https://malik-zain-555.github.io/swoop-player/#numbers)

![The Swoop Player window](site/window.png)

## Install

**[Open the download page](https://malik-zain-555.github.io/swoop-player/)**, or get
[SwoopPlayer.exe](https://github.com/Malik-Zain-555/swoop-player/releases/latest/download/SwoopPlayer.exe) for Windows 10 and 11, open it and
press Install. Or in PowerShell, which also updates it later:

```
irm https://github.com/Malik-Zain-555/swoop-player/releases/latest/download/install.ps1 | iex
```

The file is not signed, so Windows asks before the first start when you downloaded it with a browser: More info, Run anyway.

To open all your videos with it: Settings in Swoop Player, "Open videos and songs with Swoop Player". To remove it: Installed apps.

## What it does

* **Video:** 4K and HDR, decoded by the graphics chip. Preview pictures on the time line, 0.25x to 4x with unchanged voices, picture by
  picture, repeating a part, dubs, subtitles with size and delay, screenshots, a mini player, and going on where you stopped.
* **Music:** songs by artist, album and playlist, search, queue, no gaps between songs, equalizer, even volume, lyrics, sleep timer, media
  keys. It plays on when you close the window.
* **Opens** what Windows can open, and the rest through [ffmpeg](https://ffmpeg.org), which it gets by itself if you don't have it.

| Key | | Key | |
|---|---|---|---|
| Space, K | play, pause | F, double click | full screen |
| ← →, J L, Ctrl ← → | 5, 10, 60 seconds | I | mini player |
| , . | one picture back or on | C, A | next subtitles, next sound |
| ↑ ↓, mouse wheel, M | volume, mute | G H | subtitles earlier or later |
| [ ], Backspace | speed, normal speed | B | repeat a part |
| N, P | next, previous | S, Z | save the picture, fill the window |
| 0 to 9 | jump to a tenth | Ctrl+O, Ctrl+F | open, search |

## How fast

Measured on a laptop (Intel i5-1235U, 8 GB, Windows 11) against Media Player 11.2610, the one that comes with Windows:

| | Swoop Player | Media Player |
|---|---|---|
| From the start to the first picture, middle of 7 | 0.50 s | 2.13 s |
| Memory, 1080p | 185 to 196 MB | 282 to 290 MB |
| Memory, 4K 60 fps HEVC | 420 to 430 MB | 535 to 545 MB |
| Processor, 1080p | about 10 % of one core | about 10 % of one core |
| Processor, 4K 60 fps HEVC | 15 to 24 % of one core | 15 to 20 % of one core |

Both let the graphics chip decode, so while a video plays they are about equal. The difference is in starting and in memory.

## Privacy

No accounts and no ads. It talks to GitHub only: for ffmpeg, once and only if it is missing, and for new versions. To show how many people
use it, it fetches a tiny file once a day, which counts your system and has no id. It tells you before the first time, and Settings can turn
it off. See [stats](stats/README.md).

## Build

```
cargo build --release      # target/release/SwoopPlayer.exe
cargo test                 # needs ffmpeg
```

```
src/media.rs    files: Media Foundation, and ffmpeg.rs for what it can't open
src/player.rs   threads, time, seeking; dsp.rs speed and equalizer; output.rs the sound card
src/paint.rs    Direct3D 11, with the shaders in paint.hlsl
src/app.rs      what plays; watch.rs and home.rs the two screens; library.rs, queue.rs, subs.rs
packaging/  site/  stats/    installer, download page, counting users
docs/           the design, and what comes next
```

Pushing a tag like `v0.1.0` makes GitHub build it, try the installer and publish a release.

## Known limits

* Windows only. "N" editions need Microsoft's Media Feature Pack.
* Subtitles made of pictures, as on DVDs and Blu-rays, are not shown, and no copy-protected video.
* HDR is fitted to a normal screen, also on an HDR one.

## License

MIT or Apache 2.0, as you like.
