//! ffmpeg as a separate program: for files Windows cannot open, and for the subtitles inside of files.

use crate::media::{Colors, Curve, Frame, Look, Pcm, Picture, Track, RATE};
use std::{
    io::{BufReader, Read},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Stdio},
};

const NO_WINDOW: u32 = 0x0800_0000;
/// Larger pictures would be too much for a pipe, and for a processor that has to decode them.
const WIDEST: u32 = 1920;

/// Where ffmpeg is: next to this program, in the PATH, in the folder Swoop keeps it in, or where winget puts it.
pub fn find() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.to_path_buf()));
    let mut folders: Vec<PathBuf> = beside.into_iter().chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())).collect();
    if let Some(local) = dirs::data_local_dir() {
        folders.push(local.join("Swoop").join("tools"));
        folders.push(local.join("Microsoft/WinGet/Links"));
    }
    folders.into_iter().map(|f| f.join("ffmpeg.exe")).find(|f| f.is_file())
}

pub fn command() -> Result<Command, String> {
    let exe = find().ok_or("Windows cannot open this kind of file. With ffmpeg or Swoop installed it works")?;
    let mut c = Command::new(exe);
    c.args(["-hide_banner", "-nostdin"]).creation_flags(NO_WINDOW).stdin(Stdio::null());
    Ok(c)
}

#[derive(Debug, Default, PartialEq)]
pub struct Probe {
    pub duration: f64,
    /// Width, height, frames per second, shape.
    pub video: Option<(u32, u32, f64, f32)>,
    pub audio: Vec<Track>,
    /// Number among the subtitles, and what it is. Those made of pictures are left out.
    pub subtitles: Vec<(usize, Track)>,
}

/// What ffmpeg prints about a file.
pub fn tell(path: &Path) -> Result<String, String> {
    let out = command()?.arg("-i").arg(path).output().map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&out.stderr).into_owned())
}

pub fn probe(path: &Path) -> Result<Probe, String> {
    let p = read_probe(&tell(path)?);
    if p.video.is_none() && p.audio.is_empty() {
        return Err("This file is damaged, or it is not a video or a song".into());
    }
    Ok(p)
}

pub fn read_probe(text: &str) -> Probe {
    let mut p = Probe::default();
    let mut subtitles = 0;
    // Which list the name in the lines below belongs to.
    let mut last = ' ';
    for line in text.lines() {
        let line = line.trim();
        if let Some(d) = line.strip_prefix("Duration: ") {
            let clock = d.split(',').next().unwrap_or("");
            p.duration = clock.split(':').try_fold(0.0, |t, n| n.parse::<f64>().ok().map(|n| t * 60.0 + n)).unwrap_or(0.0);
        } else if let Some(s) = line.strip_prefix("Stream #") {
            last = ' ';
            let language = s.split_once('(').filter(|(a, _)| !a.contains(' ')).and_then(|(_, b)| b.split_once(')')).map_or("", |b| b.0);
            let track = Track { language: if language == "und" { String::new() } else { language.into() }, name: String::new() };
            if s.contains(" Video: ") {
                if !s.contains("(attached pic)") && p.video.is_none() {
                    p.video = read_video(s);
                }
            } else if s.contains(" Audio: ") {
                p.audio.push(track);
                last = 'a';
            } else if let Some((_, kind)) = s.split_once(" Subtitle: ") {
                if !["hdmv_pgs", "dvd_sub", "dvb_sub", "xsub"].iter().any(|k| kind.starts_with(k)) {
                    p.subtitles.push((subtitles, track));
                    last = 's';
                }
                subtitles += 1;
            }
        } else if let Some((key, name)) = line.split_once(": ").map(|(k, v)| (k.trim(), v)) {
            let track = match last {
                'a' => p.audio.last_mut(),
                's' => p.subtitles.last_mut().map(|s| &mut s.1),
                _ => None,
            };
            let boring = name.ends_with("Handler") || name.starts_with("ISO Media");
            if let Some(t) = track.filter(|t| t.name.is_empty() && (key == "title" || (key == "handler_name" && !boring))) {
                t.name = name.into();
            }
        }
    }
    p
}

fn read_video(s: &str) -> Option<(u32, u32, f64, f32)> {
    let size = |w: &str| {
        let (a, b) = w.split_once('x')?;
        Some((a.parse().ok()?, b.parse().ok()?)).filter(|(a, b): &(u32, u32)| *a > 0 && *b > 0)
    };
    let (w, h) = s.split([' ', ',']).find_map(size)?;
    let fps = s.split(", ").find_map(|p| p.strip_suffix(" fps")?.parse().ok()).filter(|f| *f > 0.0 && *f <= 240.0).unwrap_or(30.0);
    let shape = s.split_once("DAR ").and_then(|(_, d)| {
        let (a, b) = d.split([']', ',']).next()?.split_once(':')?;
        Some(a.parse::<f32>().ok()? / b.parse::<f32>().ok()?)
    });
    Some((w, h, fps, shape.filter(|s| s.is_finite() && *s > 0.0).unwrap_or(w as f32 / h as f32)))
}

/// A running ffmpeg that writes into a pipe. It ends together with this.
struct Pipe(Child, BufReader<ChildStdout>);

impl Pipe {
    fn new(path: &Path, from: f64, args: &[&str]) -> Result<Pipe, String> {
        let mut c = command()?;
        c.args(["-loglevel", "quiet"]);
        // "-ss 0" makes it lose the start of some files.
        if from > 0.0 {
            c.args(["-ss", &format!("{from:.4}")]);
        }
        c.arg("-i").arg(path).args(args).arg("-");
        let mut child = c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
        let out = child.stdout.take().expect("asked for");
        Ok(Pipe(child, BufReader::with_capacity(1 << 18, out)))
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub struct Pictures {
    path: PathBuf,
    pipe: Pipe,
    start: f64,
    count: u64,
    pub look: Look,
    pub duration: f64,
}

impl Pictures {
    pub fn open(path: &Path) -> Result<Option<Pictures>, String> {
        let p = probe(path)?;
        let Some((w, h, fps, aspect)) = p.video else { return Ok(None) };
        let width = w.clamp(2, WIDEST) & !1;
        let height = (h as u64 * width as u64 / w as u64).max(2) as u32 & !1;
        let look =
            Look { width, height, aspect, turns: 0, fps, ten_bit: false, full_range: false, colors: Colors::Bt709, curve: Curve::Normal };
        Ok(Some(Pictures { path: path.into(), pipe: Self::pipe(path, &look, 0.0)?, start: 0.0, count: 0, look, duration: p.duration }))
    }

    fn pipe(path: &Path, l: &Look, from: f64) -> Result<Pipe, String> {
        let filter = format!("scale={}:{}:out_color_matrix=bt709:out_range=tv,format=nv12", l.width, l.height);
        Pipe::new(path, from, &["-map", "0:v:0", "-an", "-sn", "-vf", &filter, "-r", &format!("{}", l.fps), "-f", "rawvideo"])
    }

    pub fn seek(&mut self, to: f64) -> Result<(), String> {
        self.pipe = Self::pipe(&self.path, &self.look, to)?;
        (self.start, self.count) = (to, 0);
        Ok(())
    }

    pub fn next(&mut self) -> Option<Frame> {
        let mut data = vec![0; (self.look.width * self.look.height * 3 / 2) as usize];
        self.pipe.1.read_exact(&mut data).ok()?;
        let length = 1.0 / self.look.fps;
        let time = self.start + self.count as f64 * length;
        self.count += 1;
        Some(Frame { time, length, look: self.look, picture: Picture::Memory(data) })
    }
}

pub struct Sounds {
    path: PathBuf,
    track: usize,
    pipe: Pipe,
    start: f64,
    count: u64,
    pub tracks: Vec<Track>,
    pub duration: f64,
}

impl Sounds {
    pub fn open(path: &Path, track: usize) -> Result<Option<Sounds>, String> {
        let p = probe(path)?;
        if p.audio.is_empty() {
            return Ok(None);
        }
        let track = if track < p.audio.len() { track } else { 0 };
        Ok(Some(Sounds { path: path.into(), track, pipe: Self::pipe(path, track, 0.0)?, start: 0.0, count: 0, tracks: p.audio, duration: p.duration }))
    }

    fn pipe(path: &Path, track: usize, from: f64) -> Result<Pipe, String> {
        Pipe::new(path, from, &["-map", &format!("0:a:{track}"), "-vn", "-sn", "-ac", "2", "-ar", &RATE.to_string(), "-f", "f32le"])
    }

    pub fn seek(&mut self, to: f64) -> Result<(), String> {
        self.pipe = Self::pipe(&self.path, self.track, to)?;
        (self.start, self.count) = (to, 0);
        Ok(())
    }

    pub fn next(&mut self) -> Option<Pcm> {
        let mut bytes = Vec::with_capacity(8192);
        self.pipe.1.by_ref().take(8192).read_to_end(&mut bytes).ok()?;
        let samples: Vec<f32> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        if samples.len() < 2 {
            return None;
        }
        let time = self.start + self.count as f64 / RATE as f64;
        self.count += samples.len() as u64 / 2;
        Some(Pcm { time, samples })
    }
}

/// One of the subtitles in a file, as SubRip text.
pub fn subtitles(path: &Path, number: usize) -> Result<String, String> {
    let mut c = command()?;
    c.args(["-loglevel", "quiet", "-i"]).arg(path).args(["-map", &format!("0:s:{number}"), "-f", "srt", "-"]);
    let out = c.output().map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAID: &str = r"Input #0, matroska,webm, from 'a.mkv':
  Duration: 01:02:03.50, start: 0.000000, bitrate: 5930 kb/s
  Stream #0:0: Video: h264 (High), yuv420p(progressive), 1440x1080 [SAR 4:3 DAR 16:9], 23.98 fps, 23.98 tbr, 1k tbn (default)
  Stream #0:1(eng): Audio: aac (LC), 48000 Hz, stereo, fltp (default)
    Metadata:
      title           : English
  Stream #0:2[0x3](urd): Audio: aac (LC), 48000 Hz, stereo, fltp
  Stream #0:3(eng): Subtitle: hdmv_pgs_subtitle
  Stream #0:4(und): Subtitle: subrip (srt)
      title           : Signs
  Stream #0:5: Video: mjpeg, yuvj420p, 600x600, 90k tbr (attached pic)";

    #[test]
    fn what_ffmpeg_says_is_understood() {
        let t = |l: &str, n: &str| Track { language: l.into(), name: n.into() };
        let p = read_probe(SAID);
        assert_eq!(p.duration, 3723.5);
        assert_eq!(p.video, Some((1440, 1080, 23.98, 16.0 / 9.0)));
        assert_eq!(p.audio, [t("eng", "English"), t("urd", "")]);
        assert_eq!(p.subtitles, [(1, t("", "Signs"))]);
    }
}
