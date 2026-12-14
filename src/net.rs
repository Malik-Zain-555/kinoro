//! What the player asks the internet for: ffmpeg, once and only if the computer does not have it; what makes
//! subtitles, once and only if the user asks for it; whether there is a new version; and, if the user agrees, to be
//! counted. The last two at most once a day.
//!
//! Counting works without any identifier. A copy fetches a tiny file that stands for "first time today", and others
//! for "first time this week" and "this month" when that is so. GitHub counts how often each was fetched, which
//! gives daily, weekly and monthly users, and nobody can tell which reports came from the same computer.

use crate::{ffmpeg, settings::Settings, win};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// "owner/name" on GitHub, set when building. Without it only the two downloads are ever asked for.
const REPO: Option<&str> = option_env!("SWOOP_PLAYER_REPO");
/// The same file Swoop uses. It never changes, so what it has to look like is known here.
const FFMPEG: &str = "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1/ffmpeg-win32-x64.gz";
const FFMPEG_HASH: &str = "8883a3dffbd0a16cf4ef95206ea05283f78908dbfb118f73c83f4951dcc06d77";

#[derive(Default, Clone)]
pub struct News {
    /// Version and page of a newer one.
    pub update: Option<(String, String)>,
    /// How far ffmpeg is, from 0 to 1.
    pub getting: Option<f32>,
    /// The day that was reported.
    pub counted: Option<i64>,
}

pub fn counts() -> bool {
    REPO.is_some_and(|r| !r.is_empty())
}

/// curl is a part of Windows since 2018.
fn curl() -> Command {
    let windows = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or("C:\\Windows".into());
    let mut c = Command::new(windows.join("System32").join("curl.exe"));
    c.args(["-fsSL", "--retry", "2", "--connect-timeout", "20"]).creation_flags(0x0800_0000).stdin(Stdio::null());
    c
}

fn get(url: &str) -> Option<Vec<u8>> {
    let out = curl().args(["-A", "swoop-player", "-m", "60", url]).output().ok()?;
    out.status.success().then_some(out.stdout)
}

pub fn today() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64 / 86_400)
}

/// Year and month of a day since 1970 (civil-from-days, Howard Hinnant).
fn month(day: i64) -> (i64, i64) {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mp = (5 * (doe - (365 * yoe + yoe / 4 - yoe / 100)) + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m)
}

/// The files to fetch on a day, given the day of the last report.
fn report(today: i64, last: Option<i64>) -> Vec<String> {
    if last.is_some_and(|l| l >= today) {
        return vec![];
    }
    // Day 0 was a Thursday, and weeks start on Monday.
    let week = |d: i64| (d + 3).div_euclid(7);
    let periods = [
        ("day", true),
        ("week", last.is_none_or(|l| week(l) != week(today))),
        ("month", last.is_none_or(|l| month(l) != month(today))),
        ("new", last.is_none()),
    ];
    periods.into_iter().filter(|(_, is)| *is).map(|(p, _)| format!("{p}-windows.txt")).collect()
}

/// "0.10.0" is newer than "0.9.2".
pub fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u32> { v.trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    parts(a) > parts(b)
}

/// On a thread of its own, so that the window never waits. Asks `settings` for what the user wants at that time.
pub fn start(news: Arc<Mutex<News>>, settings: impl Fn() -> Settings + Send + 'static, wake: Arc<dyn Fn() + Send + Sync>) {
    std::thread::spawn(move || {
        // The first seconds belong to the video.
        std::thread::sleep(Duration::from_secs(4));
        if ffmpeg::find().is_none() {
            let r = get_ffmpeg(&news, &*wake);
            crate::note(|| format!("ffmpeg: {r:?}"));
            news.lock().unwrap().getting = None;
            wake();
        }
        let Some(repo) = REPO.filter(|r| !r.is_empty()) else { return };
        let mut checked = None;
        loop {
            let (s, now) = (settings(), today());
            // Only after the user has seen what it does, and could turn it off.
            if s.be_counted && s.count_notice_seen {
                for (i, file) in report(now, s.last_counted).iter().enumerate() {
                    // The day comes first. Without a connection that fails, and then it is tried again later.
                    if get(&format!("https://github.com/{repo}/releases/download/counter/{file}")).is_none() && i == 0 {
                        break;
                    }
                    news.lock().unwrap().counted = Some(now);
                    wake();
                }
            }
            // The Store brings new versions by itself.
            if checked != Some(now) && !crate::install::from_store() {
                checked = Some(now);
                let found = get(&format!("https://api.github.com/repos/{repo}/releases/latest"));
                let v = found.and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
                if let Some(version) = v.as_ref().and_then(|v| v["tag_name"].as_str()).filter(|v| newer(v, env!("CARGO_PKG_VERSION"))) {
                    let page = format!("https://github.com/{repo}/releases/latest");
                    news.lock().unwrap().update = Some((version.trim_start_matches('v').into(), page));
                    wake();
                }
            }
            std::thread::sleep(Duration::from_secs(1800));
        }
    });
}

/// The address of a file that belongs to this version.
pub fn of_this_version(file: &str) -> Option<String> {
    let repo = REPO.filter(|r| !r.is_empty())?;
    Some(format!("https://github.com/{repo}/releases/download/v{}/{file}", env!("CARGO_PKG_VERSION")))
}

/// Where a download is until it is complete.
pub fn unfinished(to: &Path) -> PathBuf {
    to.with_extension("download")
}

pub fn hash(p: &Path) -> std::io::Result<String> {
    let (mut f, mut h, mut part) = (std::fs::File::open(p)?, Sha256::new(), vec![0; 1 << 20]);
    loop {
        match f.read(&mut part)? {
            0 => return Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => h.update(&part[..n]),
        }
    }
}

/// A download that can be stopped. What has arrived stays, and the next try goes on from there. The file appears only
/// when it has the right hash. `size` is 0 if it is not known.
pub fn fetch(url: &str, size: u64, want: &str, to: &Path, stop: &AtomicBool, progress: &dyn Fn(f32)) -> Result<(), String> {
    // After a stop and a new start, the old one may need a moment to let go of the file.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap();
    // Someone else got it in the meantime.
    if hash(to).is_ok_and(|h| h == want) {
        return Ok(());
    }
    let part = unfinished(to);
    std::fs::create_dir_all(to.parent().ok_or("no folder")?).map_err(|e| e.to_string())?;
    let have = || part.metadata().map_or(0, |m| m.len());
    // A connection that breaks is taken up again, as long as something arrives.
    let mut before = None;
    while (size == 0 || have() < size) && before != Some(have()) {
        before = Some(have());
        // It may take hours, but not a minute without anything.
        let mut c = curl().args(["--speed-time", "60", "--speed-limit", "100", "-C", "-", "-o"]).arg(&part).arg(url).spawn().map_err(|e| e.to_string())?;
        win::tie(&c);
        let done = loop {
            if let Some(s) = c.try_wait().map_err(|e| e.to_string())? {
                break s.success();
            }
            if stop.load(Relaxed) {
                let _ = c.kill();
                let _ = c.wait();
                return Err("Stopped".into());
            }
            std::thread::sleep(Duration::from_millis(300));
            progress((have() as f32 / size.max(1) as f32).min(0.99));
        };
        if done {
            break;
        }
    }
    if have() == 0 {
        return Err("The download did not work. Is there an internet connection?".into());
    }
    if have() < size {
        return Err("The download was interrupted. Try again, it goes on from there".into());
    }
    if hash(&part).map_err(|e| e.to_string())? == want {
        return std::fs::rename(&part, to).map_err(|e| e.to_string());
    }
    let _ = std::fs::remove_file(&part);
    Err("The download arrived damaged. Try again".into())
}

fn get_ffmpeg(news: &Mutex<News>, wake: &dyn Fn()) -> Result<(), String> {
    let folder = dirs::data_local_dir().ok_or("no folder")?.join("Swoop").join("tools");
    let part = folder.join(format!("ffmpeg.{}.download", std::process::id()));
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    news.lock().unwrap().getting = Some(0.0);
    wake();
    let mut c = curl().arg("-o").arg(&part).arg(FFMPEG).spawn().map_err(|e| e.to_string())?;
    win::tie(&c);
    let done = loop {
        if let Some(s) = c.try_wait().map_err(|e| e.to_string())? {
            break s.success();
        }
        std::thread::sleep(Duration::from_millis(300));
        // The size is known well enough for a bar.
        let have = part.metadata().map_or(0, |m| m.len());
        news.lock().unwrap().getting = Some((have as f32 / 29.6e6).min(0.99));
        wake();
    };
    let bytes = std::fs::read(&part);
    let _ = std::fs::remove_file(&part);
    if !done {
        return Err("no connection".into());
    }
    put(&bytes.map_err(|e| e.to_string())?, FFMPEG_HASH, &folder.join("ffmpeg.exe"))
}

/// Check what was downloaded and unpack it. The program appears only once it is complete.
fn put(packed: &[u8], want: &str, to: &Path) -> Result<(), String> {
    let hash: String = Sha256::digest(packed).iter().map(|b| format!("{b:02x}")).collect();
    if hash != want {
        return Err("the download arrived damaged".into());
    }
    let mut exe = vec![];
    flate2::read::GzDecoder::new(packed).read_to_end(&mut exe).map_err(|e| e.to_string())?;
    let part = to.with_extension(format!("{}.part", std::process::id()));
    std::fs::write(&part, exe).and_then(|()| std::fs::rename(&part, to)).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        e.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_period_is_reported_once() {
        let d = 20_800; // a Sunday, 2026-12-13
        assert_eq!((month(d), month(0)), ((2026, 12), (1970, 1)));
        let periods = |today, last| report(today, last).iter().map(|f| f.split('-').next().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(periods(d, None), ["day", "week", "month", "new"]);
        assert!(periods(d, Some(d)).is_empty());
        assert_eq!(periods(d, Some(d - 1)), ["day"]);
        assert_eq!(periods(d + 1, Some(d)), ["day", "week"]);
        assert_eq!(periods(d, Some(d - 20)), ["day", "week", "month"]);
        assert!(newer("v0.10.0", "0.9.9") && !newer("0.1.0", "0.1.0"));
    }

    #[test]
    fn only_the_expected_ffmpeg_is_kept() {
        assert_eq!(FFMPEG_HASH.len(), 64);
        let to = std::env::temp_dir().join(format!("swoop-player-tool-{}.exe", std::process::id()));
        assert!(put(b"something else", FFMPEG_HASH, &to).is_err());
        assert!(!to.exists());
    }
}
