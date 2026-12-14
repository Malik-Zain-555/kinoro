//! Finished subtitles go into the video. ffmpeg copies everything into a new file, unchanged, with the subtitles added.
//! That is checked, and takes the place of the old file as soon as nothing has it open. Until then, and if anything is
//! not as it should be, they stay in a file next to the video.

use crate::{ffmpeg, win};
use std::{
    io,
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};
use windows::{core::HSTRING, Win32::Storage::FileSystem::GetDiskFreeSpaceExW};

/// A copy that waits until the video is closed.
struct Waiting {
    video: PathBuf,
    made: PathBuf,
    srt: PathBuf,
    /// Size and time of the video the copy was made of.
    was: (u64, SystemTime),
}

static WAITING: Mutex<Vec<Waiting>> = Mutex::new(vec![]);
/// The ffmpeg that copies, and its file.
static COPYING: Mutex<Option<(Child, PathBuf)>> = Mutex::new(None);

/// Whether there can be a new file next to the video. Better known before the work than after it.
pub fn possible(video: &Path) -> bool {
    let p = copy_of(video);
    std::fs::write(&p, "").and_then(|()| std::fs::remove_file(&p)).is_ok()
}

/// Write the subtitles next to the video, where every player finds them.
pub fn write(video: &Path, srt: &str) -> io::Result<PathBuf> {
    let name = |n: u32| video.with_extension(if n == 1 { "en.srt".into() } else { format!("en.{n}.srt") });
    let to = (1..).map(name).find(|p| !p.exists()).expect("numbers do not end");
    std::fs::write(&to, srt)?;
    Ok(to)
}

/// The copy is not for the library, so it has no ending of a video.
fn copy_of(video: &Path) -> PathBuf {
    let mut p = video.as_os_str().to_owned();
    p.push(".swoop");
    p.into()
}

/// After a crash a copy can be left.
pub fn clean(video: &Path) {
    let p = copy_of(video);
    let used = COPYING.lock().unwrap().as_ref().is_some_and(|c| c.1 == p) || WAITING.lock().unwrap().iter().any(|w| w.made == p);
    if !used && p.exists() {
        let _ = std::fs::remove_file(p);
    }
}

fn state(p: &Path) -> io::Result<(u64, SystemTime)> {
    let m = p.metadata()?;
    Ok((m.len(), m.modified()?))
}

pub fn put_in(video: &Path, srt: &Path) {
    let (video, srt) = (video.to_path_buf(), srt.to_path_buf());
    std::thread::spawn(move || {
        let made = copy_of(&video);
        let r = state(&video).map_err(|e| e.to_string()).and_then(|was| copy(&video, &srt, &made).map(|()| was));
        match r {
            Ok(was) => WAITING.lock().unwrap().push(Waiting { video, made, srt, was }),
            Err(e) => {
                crate::note(|| format!("the subtitles stay next to the video: {e}"));
                let _ = std::fs::remove_file(made);
                return;
            }
        }
        // While a video plays Windows does not let it be replaced, so this only has to be tried.
        while !swap() {
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

fn copy(video: &Path, srt: &Path, to: &Path) -> Result<(), String> {
    let text = |e: io::Error| e.to_string();
    let before = ffmpeg::tell(video)?;
    let ending = video.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let (kind, words) = match ending.as_str() {
        "mp4" | "m4v" => ("mp4", "mov_text"),
        "mov" => ("mov", "mov_text"),
        "mkv" => ("matroska", "srt"),
        "webm" => ("webm", "webvtt"),
        _ => return Err(format!("not for {ending}")),
    };
    if let Some(why) = risky(&before) {
        return Err(why.into());
    }
    if video.symlink_metadata().map_err(text)?.is_symlink() {
        return Err("it is a link to another place".into());
    }
    let m = video.metadata().map_err(text)?;
    let mut free = 0;
    let folder = HSTRING::from(video.parent().ok_or("no folder")?);
    unsafe { GetDiskFreeSpaceExW(&folder, Some(&mut free), None, None) }.map_err(|e| e.to_string())?;
    if free < m.len() + m.len() / 20 + 500_000_000 {
        return Err("not enough room".into());
    }
    let n = kinds(&before).1;
    let mut c = ffmpeg::command()?;
    c.args(["-loglevel", "error", "-y", "-i"]).arg(video).args(["-f", "srt", "-i"]).arg(srt);
    // "-dn": chapters of an MP4 look like a track with data, and are written anew.
    c.args(["-map", "0", "-map", "1:0", "-dn", "-map_metadata", "0", "-map_chapters", "0", "-c", "copy"]);
    c.args([&format!("-c:s:{n}"), words, &format!("-metadata:s:s:{n}"), "language=eng"]);
    for key in ["title", "handler_name"] {
        c.args([format!("-metadata:s:s:{n}"), format!("{key}=Made by Swoop Player")]);
    }
    if kind == "mov" {
        c.args(["-movflags", "use_metadata_tags"]);
    }
    let child = c.args(["-f", kind]).arg(to).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(text)?;
    win::tie(&child);
    *COPYING.lock().unwrap() = Some((child, to.into()));
    let done = loop {
        std::thread::sleep(Duration::from_millis(200));
        let mut c = COPYING.lock().unwrap();
        let Some((child, _)) = &mut *c else { return Err("the player was closed".into()) };
        if let Some(s) = child.try_wait().map_err(text)? {
            *c = None;
            break s.success();
        }
    };
    if !done {
        return Err("ffmpeg could not copy it".into());
    }
    same(&before, &ffmpeg::tell(to)?, m.len(), to.metadata().map_err(text)?.len())?;
    // It is still the same video, so it keeps its place in lists sorted by time.
    if let (Ok(created), Ok(modified)) = (m.created(), m.modified()) {
        use std::os::windows::fs::FileTimesExt;
        let times = std::fs::FileTimes::new().set_created(created).set_modified(modified);
        let _ = std::fs::File::options().write(true).open(to).and_then(|f| f.set_times(times));
    }
    Ok(())
}

fn streams(told: &str) -> impl Iterator<Item = &str> {
    told.lines().map(str::trim_start).filter(|l| l.starts_with("Stream #"))
}

fn chapters(told: &str) -> usize {
    told.lines().filter(|l| l.trim_start().starts_with("Chapter #")).count()
}

/// Things a copy would lose.
fn risky(told: &str) -> Option<&'static str> {
    if told.contains("DOVI configuration") {
        return Some("Dolby Vision");
    }
    let named = |l: &str| chapters(told) > 0 && l.contains("bin_data (text");
    let lost = streams(told).any(|l| l.contains(": Data: ") && !named(l) || l.contains(": Unknown: "));
    lost.then_some("it has more than pictures and sound")
}

/// How many pictures, sounds and attached files there are, then subtitles, then chapters.
fn kinds(told: &str) -> (usize, usize, usize) {
    let count = |k: &str| streams(told).filter(|l| l.contains(k)).count();
    (count(": Video: ") + count(": Audio: ") + count(": Attachment: "), count(": Subtitle: "), chapters(told))
}

fn same(before: &str, after: &str, size: u64, now: u64) -> Result<(), String> {
    let (b, a) = (kinds(before), kinds(after));
    if (b.0, b.1 + 1, b.2) != a {
        return Err(format!("the copy has {a:?}, the video {b:?}"));
    }
    let (b, a) = (ffmpeg::read_probe(before).duration, ffmpeg::read_probe(after).duration);
    if (b - a).abs() > 1.0 + b * 0.002 {
        return Err(format!("the copy is {a} s long, the video {b} s"));
    }
    // Only the order of things in the file may differ.
    if now < size - size / 33 {
        return Err("the copy is too small".into());
    }
    Ok(())
}

/// Put finished copies in the place of their videos. True if none is left.
fn swap() -> bool {
    let mut all = WAITING.lock().unwrap();
    all.retain(|w| {
        // Someone else has changed or removed the video.
        if !w.made.exists() || state(&w.video).ok() != Some(w.was) {
            let _ = std::fs::remove_file(&w.made);
            return false;
        }
        let done = std::fs::rename(&w.made, &w.video).is_ok();
        if done {
            let _ = std::fs::remove_file(&w.srt);
            crate::note(|| format!("the subtitles are in {:?}", w.video.file_name().unwrap_or_default()));
        }
        !done
    });
    all.is_empty()
}

/// Before the program ends, when no video is open any more.
pub fn finish() {
    if let Some((mut c, p)) = COPYING.lock().unwrap().take() {
        let _ = c.kill();
        let _ = c.wait();
        let _ = std::fs::remove_file(p);
    }
    let until = Instant::now() + Duration::from_secs(3);
    while !swap() {
        if Instant::now() > until {
            for w in WAITING.lock().unwrap().drain(..) {
                let _ = std::fs::remove_file(w.made);
            }
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BEFORE: &str = "  Duration: 00:10:00.00, start: 0.0
  Chapters:
    Chapter #0:0: start 0.0, end 600.0
  Stream #0:0[0x1](und): Video: h264
  Stream #0:1[0x2](eng): Audio: aac
  Stream #0:2[0x3](eng): Data: bin_data (text / 0x74786574)";

    #[test]
    fn only_a_whole_copy_is_used() {
        assert_eq!(risky(BEFORE), None);
        assert!(risky(&BEFORE.replace("Chapter #", "")).is_some());
        assert!(risky(&BEFORE.replace("bin_data (text", "none (tmcd")).is_some());
        assert!(risky("DOVI configuration record: version: 1.0").is_some());
        let after = format!("{BEFORE}\n  Stream #0:3(eng): Subtitle: mov_text");
        assert_eq!(same(BEFORE, &after, 1000, 1001), Ok(()));
        assert!(same(BEFORE, BEFORE, 1000, 1001).is_err());
        assert!(same(BEFORE, &after, 1000, 900).is_err());
        assert!(same(BEFORE, &after.replace("00:10:00", "00:09:50"), 1000, 1001).is_err());
        assert!(same(BEFORE, &after.replace("Audio", "Other"), 1000, 1001).is_err());
    }

    #[test]
    fn a_folder_that_cannot_be_written_to_is_noticed() {
        assert!(possible(&std::env::temp_dir().join("swoop-player-a.mp4")));
        assert!(!possible(Path::new("C:\\no such folder\\a.mp4")));
    }

    #[test]
    fn subtitles_go_into_the_video_once_it_is_closed() {
        let d = std::env::temp_dir().join(format!("swoop-player-keep-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for (name, words) in [("a.mp4", "mov_text"), ("b 'q' #1.mkv", "subrip"), ("c.webm", "webvtt")] {
            let video = d.join(name);
            let codecs: &[&str] = if name.ends_with("webm") { &["-c:v", "libvpx", "-c:a", "libopus"] } else { &[] };
            let mut c = ffmpeg::command().unwrap();
            c.args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x180:d=3", "-f", "lavfi", "-i", "sine=d=3"]);
            assert!(c.args(codecs).args(["-metadata", "title=Mine"]).arg(&video).status().unwrap().success());
            let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
            std::fs::File::options().write(true).open(&video).unwrap().set_modified(old).unwrap();
            let srt = write(&video, "1\n00:00:01,000 --> 00:00:02,000\nHello\nyou\n\n").unwrap();
            assert!(srt.file_name() == Path::new(name).with_extension("en.srt").file_name());
            // Open the way Windows opens what it plays.
            let open = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::File::options().read(true), 1).open(&video).unwrap();
            let (was, made) = (state(&video).unwrap(), copy_of(&video));
            copy(&video, &srt, &made).unwrap();
            WAITING.lock().unwrap().push(Waiting { video: video.clone(), made: made.clone(), srt: srt.clone(), was });
            assert!(!swap() && srt.exists());
            drop(open);
            assert!(swap() && !srt.exists() && !made.exists());
            let told = ffmpeg::tell(&video).unwrap();
            assert!(told.contains(words) && told.contains("Mine") && (words == "webvtt" || told.contains("Made by Swoop Player")), "{told}");
            assert_eq!(video.metadata().unwrap().modified().unwrap(), old);
            assert_eq!(crate::subs::parse(&ffmpeg::subtitles(&video, 0).unwrap())[0].text, "Hello\nyou");
        }
        std::fs::remove_dir_all(d).unwrap();
    }
}
