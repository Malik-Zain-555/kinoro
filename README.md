<img src="packaging/icon.png" width="96" align="right" alt="">

# Kinoro

Until version 0.1.0 it was called Swoop Player. Installing Kinoro replaces it and keeps its playlists and settings.

A fast video and music player for Windows, written in Rust. The companion of [Swoop](https://github.com/Malik-Zain-555/swoop), which downloads videos.

[![Version](https://img.shields.io/github/v/release/Malik-Zain-555/kinoro?label=version&color=ff8f55)](https://github.com/Malik-Zain-555/kinoro/releases/latest)
[![Downloads](https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2FMalik-Zain-555%2Fkinoro%2Fstats%2Fdownloads.json)](https://malik-zain-555.github.io/kinoro/#numbers)
[![Users today](https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2FMalik-Zain-555%2Fkinoro%2Fstats%2Ftoday.json)](https://malik-zain-555.github.io/kinoro/#numbers)
[![Users this month](https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2FMalik-Zain-555%2Fkinoro%2Fstats%2Fmonth.json)](https://malik-zain-555.github.io/kinoro/#numbers)

![The Kinoro window](site/window.png)

## Install

**[Get Kinoro from the Microsoft Store](https://apps.microsoft.com/detail/9P6MRZ0BQDFL)**. It is free, installs without a warning and stays up to date.

Without the Store: [open the download page](https://malik-zain-555.github.io/kinoro/), or get
[Kinoro.exe](https://github.com/Malik-Zain-555/kinoro/releases/latest/download/Kinoro.exe) for Windows 10 and 11, open it and
press Install. Or in PowerShell, which also updates it later:

```
irm https://github.com/Malik-Zain-555/kinoro/releases/latest/download/install.ps1 | iex
```

The file is not signed, so Windows asks before the first start when you downloaded it with a browser: More info, Run anyway.

To open all your videos with it: Settings in Kinoro, "Open videos and songs with Kinoro". To remove it: Installed apps.

## What it does

* **Video:** 4K and HDR, decoded by the graphics chip. Preview pictures on the time line, 0.25x to 4x with unchanged voices, picture by
  picture, repeating a part, dubs, subtitles with size and delay, screenshots, a mini player, and going on where you stopped.
* **Music:** songs by artist, album and playlist, search, queue, no gaps between songs, equalizer, even volume, lyrics, sleep timer, media
  keys. It plays on when you close the window.
* **English subtitles for videos that have none,** made from what is said, without the internet. Lines appear while you watch, and in the
  end they are put into the video. See [below](#subtitles).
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

## Subtitles

The installation asks whether you want them, because they need a download of 730 MB, once. Then use the subtitle button, "Make English
subtitles". If you said no before, it asks again there. After that nothing leaves your computer.
It starts where you are in the video, the first lines come within seconds, and on a laptop (Intel i5-1235U) an hour takes about 5 minutes.
In a talk, about 2 or 3 of 100 words are wrong. Shouts and noisy scenes are harder, and only English works for now.

The finished lines go into MP4, MKV, WebM and MOV files, without touching picture and sound. Where that is not safe they are saved next to
the video as `.en.srt`. Settings can remove the download again.

The speech model is [Parakeet TDT 0.6b v2](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2) by NVIDIA,
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), [made smaller](https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v2-gguf)
to 8 bits by Handy Computer. It runs in [wavo](https://github.com/vladkens/wavo), which is written in Rust.

## How fast

Measured on a laptop (Intel i5-1235U, 8 GB, Windows 11) against Media Player 11.2610, the one that comes with Windows:

| | Kinoro | Media Player |
|---|---|---|
| From the start to the first picture, middle of 7 | 0.50 s | 2.13 s |
| Memory, 1080p | 185 to 196 MB | 282 to 290 MB |
| Memory, 4K 60 fps HEVC | 420 to 430 MB | 535 to 545 MB |
| Processor, 1080p | about 10 % of one core | about 10 % of one core |
| Processor, 4K 60 fps HEVC | 15 to 24 % of one core | 15 to 20 % of one core |

Both let the graphics chip decode, so while a video plays they are about equal. The difference is in starting and in memory.

## Privacy

No accounts and no ads. It talks to GitHub: for ffmpeg, once and only if it is missing, and for new versions. If you ask for English
subtitles, it gets what makes them once from GitHub and Hugging Face. To show how many people
use it, it fetches a tiny file once a day, which counts your system and has no id. It tells you before the first time, and Settings can turn
it off. See [stats](stats/README.md).

## Build

```
cargo build --release --workspace      # target/release/Kinoro.exe and KinoroSpeech.exe
cargo test --workspace                 # needs ffmpeg
```

```
src/app.rs          what plays, keys, subtitles: the middle of everything
src/play/          media.rs reads files (ffmpeg.rs for what Windows can't open); player.rs threads, time,
                   seeking; dsp.rs speed and equalizer; output.rs the sound card; paint.rs Direct3D 11
src/collection/    library.rs the user's files, queue.rs, settings.rs with playlists
src/subtitles/     subs.rs reads them; speech.rs runs speech/, which makes them; keep.rs puts them into the video
src/screens/       home.rs the library, watch.rs the video, widgets.rs and fonts.rs
src/system/        win.rs, install.rs, net.rs, script.rs (test steps)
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
