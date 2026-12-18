//! Writes down what is said in a video. Kinoro starts this, see docs/subtitles.md.
//!
//! KinoroSpeech --model M --ffmpeg F --file V --track N --from SECONDS --length SECONDS [--done A-B,C-D] [--cpu]
//!
//! Says, with tabs between: "line from to text" (a second row after another tab), "part from to" once the lines of
//! that part are all said, "done fraction", and at last "end" or "fail why". `--done` names parts made before. Hears "at SECONDS" when the viewer goes somewhere else, and stops when its input ends.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod gaps;
mod lines;

use std::{
    io::{BufRead, Read, Write},
    path::PathBuf,
    process::{Child, ChildStdout, Command, Stdio},
    sync::{Arc, Mutex},
};

/// What the model wants.
const RATE: f64 = 16_000.0;
/// A little more than a part is read, so that it can end in a rest.
const MORE: f64 = 5.0;
/// The sound before the viewer's place that may be looked at for a rest to start in.
const BEFORE: f64 = 8.0;

type Problem = Box<dyn std::error::Error + Send + Sync>;

struct Job {
    model: PathBuf,
    ffmpeg: PathBuf,
    file: PathBuf,
    track: u32,
    from: f64,
    length: f64,
    cpu: bool,
    done: String,
}

fn job() -> Result<Job, Problem> {
    let mut args = std::env::args_os().skip(1);
    let mut j = Job { model: "".into(), ffmpeg: "".into(), file: "".into(), track: 0, from: 0.0, length: 0.0, cpu: false, done: String::new() };
    while let Some(name) = args.next() {
        if name == "--cpu" {
            j.cpu = true;
            continue;
        }
        let value = args.next().ok_or("a value is missing")?;
        let number = || value.to_string_lossy().parse::<f64>();
        match name.to_string_lossy().as_ref() {
            "--model" => j.model = value.into(),
            "--ffmpeg" => j.ffmpeg = value.into(),
            "--file" => j.file = value.into(),
            "--track" => j.track = number()? as u32,
            "--from" => j.from = number()?,
            "--length" => j.length = number()?,
            "--done" => j.done = value.to_string_lossy().into_owned(),
            other => return Err(format!("unknown argument {other}").into()),
        }
    }
    if !(j.length > 0.0 && j.from.is_finite()) {
        return Err("the length of the video is not known".into());
    }
    Ok(j)
}

/// The sound from one place on.
struct Sound {
    child: Child,
    out: ChildStdout,
    /// Read, but not used yet.
    kept: Vec<f32>,
    /// Where `kept` starts.
    at: f64,
    over: bool,
}

impl Sound {
    fn open(j: &Job, at: f64) -> Result<Sound, Problem> {
        let mut c = Command::new(&j.ffmpeg);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
        c.args(["-nostdin", "-loglevel", "quiet"]);
        if at > 0.0 {
            c.args(["-ss", &format!("{at:.4}")]);
        }
        c.arg("-i").arg(&j.file).args(["-map", &format!("0:a:{}", j.track), "-vn", "-sn", "-dn", "-ac", "1"]);
        // Sound that starts late or has holes keeps its time.
        c.args(["-af", "aresample=16000:async=1:first_pts=0", "-f", "s16le", "-"]);
        let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let out = child.stdout.take().expect("asked for");
        Ok(Sound { child, out, kept: vec![], at, over: false })
    }

    /// Have this many seconds ready, if there are so many.
    fn fill(&mut self, seconds: f64) -> Result<(), Problem> {
        let want = ((seconds * RATE) as usize).saturating_sub(self.kept.len());
        if want > 0 && !self.over {
            let mut bytes = Vec::with_capacity(want * 2);
            (&mut self.out).take(want as u64 * 2).read_to_end(&mut bytes)?;
            self.over = bytes.len() < want * 2;
            self.kept.extend(bytes.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b) as f32 / 32768.0));
        }
        Ok(())
    }

    fn drop_first(&mut self, samples: usize) {
        self.kept.drain(..samples);
        self.at += samples as f64 / RATE;
    }

    /// Start in the quietest moment before the viewer's place, so that no word is cut.
    fn start_in_a_rest(&mut self, before: f64) -> Result<(), Problem> {
        self.fill(before)?;
        let step = RATE as usize / 5;
        let loud = |s: &[f32]| s.iter().map(|x| x * x).sum::<f32>();
        let quiet = self.kept.chunks_exact(step).map(loud).enumerate().min_by(|a, b| a.1.total_cmp(&b.1));
        self.drop_first(quiet.map_or(0, |(i, _)| i * step + step / 2));
        Ok(())
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn say(text: &str) {
    let mut out = std::io::stdout().lock();
    // Nobody listens any more.
    if writeln!(out, "{text}").and_then(|()| out.flush()).is_err() {
        std::process::exit(0);
    }
}

/// A graphics card with its own memory is the fastest. A chip that shares it with the processor is busy with the video:
/// 4K at 60 pictures a second lost every eighth one, and none with the work on the processor, which is nearly as fast.
fn load(j: &Job) -> Result<wavo::Model, Problem> {
    let card = || wavo::first_gpus().is_ok_and(|d| d.first().is_some_and(|d| d.kind == wavo::DeviceKind::DiscreteGpu));
    if !j.cpu && card() {
        match wavo::Model::load_with(&j.model, wavo::Backend::Gpu) {
            Ok(m) => return Ok(m),
            Err(e) => say(&format!("note\tthe graphics card does not work: {e}")),
        }
    }
    Ok(wavo::Model::load_with(&j.model, wavo::Backend::Cpu)?)
}

fn work(j: &Job, wanted: &Mutex<f64>) -> Result<(), Problem> {
    let mut model = load(j)?;
    say(&format!("note\t{}", model.device().name));
    let mut done = gaps::Done::parse(&j.done);
    let mut sound: Option<Sound> = None;
    // The first parts are short, because someone waits for them.
    let mut part = 12.0;
    loop {
        let at = *wanted.lock().unwrap();
        let Some((from, to, at)) = done.next(at, j.length) else { return Ok(()) };
        let s = match sound.take().filter(|s| (s.at - from).abs() < 0.05 && at - from < part) {
            Some(s) => sound.insert(s),
            None => {
                part = 12.0;
                let start = (at - BEFORE).max(from);
                let s = sound.insert(Sound::open(j, start)?);
                if start > from {
                    s.start_in_a_rest(at - start)?;
                }
                s
            }
        };
        let left = to - s.at;
        s.fill((part + MORE).min(left))?;
        // The last part of the gap, or a part up to a rest.
        let last = s.over || left <= part + MORE;
        let n = if last { s.kept.len() } else { wavo::split(&s.kept, (part * 1000.0) as u32)[0].end };
        let said = match model.transcribe(&s.kept[..n]) {
            Ok(t) => t,
            Err(e) if model.device().kind != wavo::DeviceKind::Cpu => {
                say(&format!("note\tthe graphics card gave up: {e}"));
                model = wavo::Model::load_with(&j.model, wavo::Backend::Cpu)?;
                model.transcribe(&s.kept[..n])?
            }
            Err(e) => return Err(e.into()),
        };
        let start = s.at;
        let seconds = |ms: u32| start + ms as f64 / 1000.0;
        let words: Vec<lines::Word> =
            said.words().into_iter().map(|w| lines::Word { from: seconds(w.start_ms), to: seconds(w.end_ms), text: w.text }).collect();
        let end = start + n as f64 / RATE;
        for l in lines::lines(&words, end) {
            say(&format!("line\t{:.3}\t{:.3}\t{}", l.from, l.to, l.text.replace('\n', "\t")));
        }
        // Sound that ends early, before the picture does, is done too.
        let finished = if last { to } else { end };
        done.add(start, finished);
        say(&format!("part\t{start:.3}\t{finished:.3}"));
        s.drop_first(n);
        if last {
            sound = None;
        }
        say(&format!("done\t{:.4}", (done.seconds() / j.length).min(1.0)));
        part = (part * 2.0).min(60.0);
    }
}

fn main() {
    let result = job().and_then(|j| {
        let wanted = Arc::new(Mutex::new(j.from));
        let w = wanted.clone();
        std::thread::spawn(move || {
            for l in std::io::stdin().lock().lines().map_while(Result::ok) {
                if let Some(at) = l.strip_prefix("at ").and_then(|t| t.trim().parse::<f64>().ok()).filter(|t| t.is_finite()) {
                    *w.lock().unwrap() = at;
                }
            }
            // The player is gone or wants no more.
            std::process::exit(0);
        });
        work(&j, &wanted)
    });
    match result {
        Ok(()) => say("end"),
        Err(e) => {
            say(&format!("fail\t{}", e.to_string().replace(['\n', '\t'], " ")));
            std::process::exit(1);
        }
    }
}
