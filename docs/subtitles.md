# Offline English subtitles: design

Approved 2026-12-14, after measuring four models.

## Why
Many downloads have no subtitles. Nothing should leave the computer to get some, and the player has to stay small and quick.

## What the user meets
- The installation asks, in its middle, whether the 730 MB for subtitles should come too. The installed player then gets them while it
  can already be used, shows how far it is, and goes on after a restart. Who said no can still say yes later:
- The subtitle menu offers "Make English subtitles". The first time it says that this needs a 730 MB download, and asks.
- Work starts at the place that plays, so lines appear soon; a jump to another place moves the work there.
- The menu shows how far it is, and can stop it. Nothing is written before it is finished.
- The finished lines go into the video file. If that is not safe or not possible they are a file next to it: "name.en.srt".

## How
- **Model:** Parakeet TDT 0.6b v2 (NVIDIA, CC BY 4.0), 8 bit. Half the mistakes of the small ones with music or books, and it
  knows when each word was said. Moonshine (77 MB), Whisper base and Cohere nano were the others.
- **Engine:** `wavo`, pure Rust, MIT, pinned to one exact version, without its network part. Its code was read: no processes, no
  network, no files but the model; `unsafe` only for processor instructions and shaders.
- **Own program:** `speech/` builds KinoroSpeech.exe. It is fetched together with the model. The player keeps its size, a crash there
  cannot take it down, and the memory is free afterwards. The player knows the hash of both files.
- **Talking:** arguments in, one line of text per result out (`line`, `part`, `done`, `end`, `fail`), `at <seconds>` to move. When the
  player is gone its input ends, and it stops.
- **Closing halfway loses nothing:** `part from to` follows the lines of each finished part. The player keeps those lines and parts
  in `speech/progress/`, one file per video and per version of it (path, size, time of change), and gives them back with
  `--done a-b,c-d` next time. The file goes once the subtitles are in the video; ones untouched for a month are removed.
- **Where it runs:** on the processor with low priority. Only a graphics card with its own memory is used instead, because on a
  shared one a 4K video at 60 pictures a second lost every eighth picture, and none with the processor.
- **Into the video:** ffmpeg copies everything into a new file next to it, unchanged, plus the lines. That is checked (same length,
  same tracks) and takes the place of the old one once nothing has it open. Files with data ffmpeg would lose (Dolby Vision, camera
  data) keep the file next to them.

## Measured
On an Intel i5-1235U with 8 GB, without using its graphics chip: the first line after 1 to 2 seconds, an hour of speech in 4.9
minutes, 825 MB of memory while it works. Wrong words of 100: 2.5 in a talk, also with music under it or a second voice at half
the volume, 2.9 in read books. In the action film Tears of Steel most of what is spoken is right, and shouts in the battle are missing.

## Not now
Other languages (picked for later, needs another model), songs, telling speakers apart.

## It fails if
A video is damaged or loses something, the picture stutters while it works, or it starts a big download without asking.
