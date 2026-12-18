//! English subtitles from the sound, see docs/subtitles.md. A program of its own does the work. This gets it and its
//! model when they are needed for the first time, starts it, and takes what it says.

use crate::{
    ffmpeg, install, keep, net,
    subs::{self, Line},
    win,
};
use std::{
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc, Mutex,
    },
};

/// NVIDIA's Parakeet TDT 0.6b v2 with 8 bits, CC BY 4.0. This exact file never changes.
const MODEL: &str = "https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v2-gguf/resolve/58239cf6d0ecb0af921e7936c1e5e0a8dba91dbb/parakeet-tdt-0.6b-v2-Q8_0.gguf";
const MODEL_HASH: &str = "f0d0e99cebb6d3b83f1f7069b82b5d3c2e39a54545b0da039cb4bafd9c4e5caa";
const MODEL_SIZE: u64 = 729_574_912;
const MODEL_FILE: &str = "parakeet-v2.gguf";
const PROGRAM: &str = "KinoroSpeech.exe";
/// Set when GitHub builds a release. Without it the program next to this one is used, as after `cargo build`.
const PROGRAM_HASH: Option<&str> = option_env!("KINORO_SPEECH_HASH");
/// A video comes first.
const BELOW_NORMAL: u32 = 0x4000;
const NO_WINDOW: u32 = 0x0800_0000;

fn folder() -> Option<PathBuf> {
    // For tests.
    if let Some(f) = std::env::var_os("KINORO_SPEECH") {
        return Some(f.into());
    }
    Some(dirs::data_local_dir()?.join("Kinoro").join("speech"))
}

/// Whether the big download has been made.
pub fn is_here() -> bool {
    folder().is_some_and(|f| f.join(MODEL_FILE).is_file())
}

/// Remove everything that was downloaded for this.
pub fn remove() {
    let Some(f) = folder() else { return };
    for name in [MODEL_FILE, PROGRAM] {
        let _ = std::fs::remove_file(f.join(name));
        let _ = std::fs::remove_file(net::unfinished(&f.join(name)));
    }
    // Only if nothing else is in them.
    let _ = std::fs::remove_dir(&f);
    let _ = f.parent().map(std::fs::remove_dir);
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stage {
    Getting(f32),
    Starting,
    Working(f32),
    /// The file with the finished subtitles.
    Done(PathBuf),
    Failed(String),
}

/// What the program says.
#[derive(Debug, PartialEq)]
enum Said {
    Line(Line),
    Part(f32),
    End,
    Fail(String),
    Note(String),
}

fn understand(l: &str) -> Option<Said> {
    let (kind, rest) = l.split_once('\t').unwrap_or((l, ""));
    Some(match kind {
        "line" => {
            let mut p = rest.splitn(3, '\t');
            let (from, to) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?);
            Said::Line(Line { from, to, text: p.next()?.replace('\t', "\n") })
        }
        "done" => Said::Part(rest.parse().ok()?),
        "end" => Said::End,
        "fail" => Said::Fail(rest.into()),
        "note" => Said::Note(rest.into()),
        _ => return None,
    })
}

type Wake = Arc<dyn Fn() + Send + Sync>;

/// The program and the model, downloaded if they are not there.
fn get(stop: &AtomicBool, progress: &dyn Fn(f32)) -> Result<(PathBuf, PathBuf), String> {
    let folder = folder().ok_or("There is no place for the download")?;
    let model = folder.join(MODEL_FILE);
    // In the package of the Store it is next to the player.
    let program = match PROGRAM_HASH.filter(|_| !install::from_store()) {
        Some(hash) => {
            let p = folder.join(PROGRAM);
            // A new version of the player can come with a new one of this.
            if net::hash(&p).ok().as_deref() != Some(hash) {
                let _ = std::fs::remove_file(net::unfinished(&p)); // it may be of another version
                net::fetch(&net::of_this_version(PROGRAM).ok_or("no address")?, 0, hash, &p, stop, &|_| {})?;
            }
            p
        }
        None => std::env::current_exe().map_err(|e| e.to_string())?.with_file_name(PROGRAM),
    };
    if !model.is_file() {
        progress(0.0);
        net::fetch(MODEL, MODEL_SIZE, MODEL_HASH, &model, stop, progress)?;
    }
    Ok((program, model))
}

/// The download for someone who said yes while installing. It goes on at the next start if the player is closed.
pub struct Getting {
    stopped: Arc<AtomicBool>,
    /// How far it is, and how it ended.
    state: Arc<Mutex<(Option<f32>, Option<Result<(), String>>)>>,
}

impl Getting {
    pub fn start(wake: Wake) -> Getting {
        let g = Getting { stopped: Arc::default(), state: Arc::default() };
        let (stopped, state) = (g.stopped.clone(), g.state.clone());
        std::thread::spawn(move || {
            let r = get(&stopped, &|p| {
                state.lock().unwrap().0 = Some(p);
                wake();
            });
            crate::note(|| format!("getting what makes subtitles: {:?}", r.as_ref().map(drop)));
            state.lock().unwrap().1 = Some(r.map(drop));
            wake();
        });
        g
    }

    /// None while nothing big has to be downloaded.
    pub fn part(&self) -> Option<f32> {
        self.state.lock().unwrap().0
    }

    pub fn ended(&self) -> Option<Result<(), String>> {
        self.state.lock().unwrap().1.clone()
    }
}

impl Drop for Getting {
    fn drop(&mut self) {
        self.stopped.store(true, Relaxed);
    }
}

/// Subtitles that are being made for one video. Dropping it stops the work.
pub struct Making {
    pub file: PathBuf,
    work: Arc<Work>,
}

struct Work {
    file: PathBuf,
    track: usize,
    length: f64,
    wake: Wake,
    stage: Mutex<Stage>,
    /// In order, and whether there are new ones.
    lines: Mutex<(Vec<Line>, bool)>,
    stopped: AtomicBool,
    /// The program, and where it hears about jumps.
    running: Mutex<Option<(Child, ChildStdin)>>,
    /// Where the viewer is.
    place: Mutex<f64>,
}

impl Making {
    pub fn start(file: &Path, track: usize, at: f64, length: f64, wake: Wake) -> Making {
        let work = Arc::new(Work {
            file: file.into(),
            track,
            length,
            wake,
            stage: Mutex::new(Stage::Starting),
            lines: Mutex::default(),
            stopped: AtomicBool::new(false),
            running: Mutex::default(),
            place: Mutex::new(at),
        });
        let w = work.clone();
        std::thread::spawn(move || {
            let end = w.all().map_or_else(Stage::Failed, Stage::Done);
            crate::note(|| format!("subtitles: {end:?}"));
            w.set(end);
        });
        Making { file: file.into(), work }
    }

    pub fn stage(&self) -> Stage {
        self.work.stage.lock().unwrap().clone()
    }

    pub fn lines(&self) -> Vec<Line> {
        self.work.lines.lock().unwrap().0.clone()
    }

    /// The lines, if there are new ones.
    pub fn new_lines(&self) -> Option<Vec<Line>> {
        let mut l = self.work.lines.lock().unwrap();
        std::mem::take(&mut l.1).then(|| l.0.clone())
    }

    /// The viewer is there now.
    pub fn go_to(&self, at: f64) {
        *self.work.place.lock().unwrap() = at;
        if let Some((_, input)) = &mut *self.work.running.lock().unwrap() {
            let _ = writeln!(input, "at {at:.3}");
        }
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        self.work.stopped.store(true, Relaxed);
        if let Some((c, _)) = &mut *self.work.running.lock().unwrap() {
            let _ = c.kill();
        }
    }
}

impl Work {
    fn set(&self, s: Stage) {
        *self.stage.lock().unwrap() = s;
        (self.wake)();
    }

    /// From the download to the finished file.
    fn all(&self) -> Result<PathBuf, String> {
        let ffmpeg = ffmpeg::find().ok_or("This needs ffmpeg, which is being downloaded. Try again in a moment")?;
        if !keep::possible(&self.file) {
            return Err("Nothing can be saved in the folder of this video, so it cannot get subtitles".into());
        }
        let (program, model) = get(&self.stopped, &|p| self.set(Stage::Getting(p)))?;
        let mut whole = false;
        for again in [false, true] {
            self.set(Stage::Starting);
            *self.lines.lock().unwrap() = (vec![], true);
            let mut c = Command::new(&program);
            c.arg("--model").arg(&model).arg("--ffmpeg").arg(&ffmpeg).arg("--file").arg(&self.file);
            c.args(["--track", &self.track.to_string(), "--length", &format!("{:.3}", self.length)]);
            c.args(["--from", &format!("{:.3}", *self.place.lock().unwrap())]);
            // A driver can take a whole program down. The processor always works.
            if again {
                c.arg("--cpu");
            }
            whole = self.listen(c)?;
            if whole {
                break;
            }
            crate::note(|| "the speech program ended by itself".into());
        }
        if !whole {
            return Err("The subtitles could not be made, because the program for it stops by itself".into());
        }
        let lines = self.lines.lock().unwrap().0.clone();
        if lines.is_empty() {
            return Err("No English speech was found in this video".into());
        }
        let srt = keep::write(&self.file, &subs::to_srt(&lines)).map_err(|e| format!("The subtitles could not be saved: {e}"))?;
        keep::put_in(&self.file, &srt);
        Ok(srt)
    }

    /// Take everything the program says until its end. False if it ended without a word about why.
    fn listen(&self, mut c: Command) -> Result<bool, String> {
        c.creation_flags(BELOW_NORMAL | NO_WINDOW).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = c.spawn().map_err(|e| format!("The subtitles could not be started: {e}"))?;
        win::tie(&child);
        let out = child.stdout.take().expect("asked for");
        let input = child.stdin.take().expect("asked for");
        *self.running.lock().unwrap() = Some((child, input));
        let mut result = Ok(false);
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            // Also when it was stopped before there was something to stop.
            if self.stopped.load(Relaxed) {
                break;
            }
            match understand(&l) {
                Some(Said::Line(l)) => {
                    let mut all = self.lines.lock().unwrap();
                    let at = all.0.partition_point(|o| o.from <= l.from);
                    all.0.insert(at, l);
                    all.1 = true;
                }
                Some(Said::Part(p)) => self.set(Stage::Working(p)),
                Some(Said::End) => result = Ok(true),
                Some(Said::Fail(why)) => result = Err(format!("The subtitles could not be made: {why}")),
                Some(Said::Note(n)) => crate::note(|| format!("speech: {n}")),
                None => {}
            }
        }
        if let Some((mut c, _)) = self.running.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if self.stopped.load(Relaxed) { Err("Stopped".into()) } else { result }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_program_says_is_understood() {
        let line = understand("line\t1.5\t2.25\tone\ttwo");
        assert_eq!(line, Some(Said::Line(Line { from: 1.5, to: 2.25, text: "one\ntwo".into() })));
        assert_eq!(understand("done\t0.5"), Some(Said::Part(0.5)));
        assert_eq!(understand("end"), Some(Said::End));
        assert_eq!(understand("fail\tno sound"), Some(Said::Fail("no sound".into())));
        assert!(understand("line\tx\t2\ta").is_none() && understand("").is_none());
        assert_eq!(MODEL_HASH.len(), 64);
    }
}
