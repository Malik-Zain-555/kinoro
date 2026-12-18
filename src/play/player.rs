//! Plays one file after the other. One thread reads pictures ahead, another one reads sound and keeps the time: what
//! the sound card has played is where we are. The window only asks for the picture that is due.

use crate::{
    dsp::{trim_start, Shape, Tempo, Tone},
    gpu::Gpu,
    media::{self, Audio, Frame, Look, Track, Video, RATE},
    output::Output,
};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering::SeqCst},
        mpsc::{channel, Receiver, RecvTimeoutError, Sender},
        Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};

pub const SONGS: [&str; 11] = ["mp3", "m4a", "flac", "opus", "ogg", "oga", "wav", "wma", "aac", "aiff", "ape"];
const VIDEOS: [&str; 17] =
    ["mp4", "mkv", "webm", "mov", "avi", "m4v", "ts", "m2ts", "mts", "wmv", "flv", "mpg", "mpeg", "3gp", "ogv", "vob", "asf"];

fn ends_with(p: &Path, kinds: &[&str]) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| kinds.iter().any(|k| k.eq_ignore_ascii_case(e)))
}
pub fn is_song(p: &Path) -> bool {
    ends_with(p, &SONGS)
}
pub fn is_media(p: &Path) -> bool {
    is_song(p) || ends_with(p, &VIDEOS)
}
pub fn kinds() -> impl Iterator<Item = &'static str> {
    VIDEOS.into_iter().chain(SONGS)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The file is open and its `Info` is there.
    Opened,
    Failed(String),
    /// The file given with `next` has taken over without a gap.
    Advanced,
    Ended,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Info {
    pub path: PathBuf,
    pub duration: f64,
    pub look: Option<Look>,
    pub tracks: Vec<Track>,
    pub track: usize,
}

enum Do {
    Open { path: PathBuf, at: f64, play: bool, track: usize },
    Close,
    Play(bool),
    Seek(f64),
    Step(i32),
    Speed(f64),
    Volume(f32),
    Tone(Tone),
    Track(usize),
    Next(Option<PathBuf>),
    Repeat(Option<(f64, f64)>),
}

/// Where we are, known at one moment and counted on from there.
#[derive(Clone, Copy)]
struct Anchor {
    media: f64,
    at: Instant,
    speed: f64,
    running: bool,
}

impl Anchor {
    fn now(&self) -> f64 {
        if self.running { self.media + self.at.elapsed().as_secs_f64() * self.speed } else { self.media }
    }
}

#[derive(Clone, PartialEq, Debug)]
enum Pictures {
    Pending,
    Ready,
    None,
    Failed(String),
}

struct Ahead {
    frames: VecDeque<(u64, Frame)>,
    /// What the reader should do, until it has taken it.
    wish: Option<(Option<PathBuf>, f64)>,
    state: Pictures,
    ended: bool,
    count: u64,
}

struct Shared {
    anchor: Mutex<Anchor>,
    ahead: Mutex<Ahead>,
    changed: Condvar,
    /// Goes up with every file and every seek. Pictures from before do not count any more.
    turn: AtomicU64,
    info: Mutex<Info>,
    events: Mutex<Vec<Event>>,
    playing: Mutex<bool>,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn tell(&self, e: Event) {
        self.events.lock().unwrap().push(e);
        (self.wake)();
    }

    fn wish(&self, path: Option<PathBuf>, at: f64) {
        let mut a = self.ahead.lock().unwrap();
        self.turn.fetch_add(1, SeqCst);
        a.frames.clear();
        (a.wish, a.state, a.ended) = (Some((path, at)), Pictures::Pending, false);
        self.changed.notify_all();
    }

    /// Drop the pictures whose time is over, but always keep the last one.
    fn advance(&self, now: f64) -> std::sync::MutexGuard<'_, Ahead> {
        let mut a = self.ahead.lock().unwrap();
        let mut dropped = false;
        while a.frames.get(1).is_some_and(|(_, f)| f.time <= now + 0.002) {
            a.frames.pop_front();
            dropped = true;
        }
        if dropped {
            self.changed.notify_all();
        }
        a
    }
}

pub struct Player {
    tell: Sender<Do>,
    shared: Arc<Shared>,
}

impl Player {
    /// `wake` is called from other threads when there is something new to show.
    pub fn new(gpu: Gpu, wake: impl Fn() + Send + Sync + 'static) -> Player {
        let shared = Arc::new(Shared {
            anchor: Mutex::new(Anchor { media: 0.0, at: Instant::now(), speed: 1.0, running: false }),
            ahead: Mutex::new(Ahead { frames: VecDeque::new(), wish: None, state: Pictures::None, ended: false, count: 0 }),
            changed: Condvar::new(),
            turn: AtomicU64::new(0),
            info: Mutex::default(),
            events: Mutex::default(),
            playing: Mutex::new(false),
            wake: Box::new(wake),
        });
        let (tell, told) = channel();
        let s = shared.clone();
        std::thread::Builder::new().name("pictures".into()).spawn(move || read_pictures(s, gpu)).expect("a thread");
        let s = shared.clone();
        std::thread::Builder::new().name("sound".into()).spawn(move || Engine::new(s).run(told)).expect("a thread");
        Player { tell, shared }
    }

    fn send(&self, d: Do) {
        let _ = self.tell.send(d);
    }

    pub fn open(&self, path: &Path, at: f64, play: bool, track: usize) {
        *self.shared.playing.lock().unwrap() = play;
        self.send(Do::Open { path: path.into(), at, play, track });
    }
    pub fn close(&self) {
        *self.shared.playing.lock().unwrap() = false;
        self.send(Do::Close);
    }
    pub fn play(&self, on: bool) {
        *self.shared.playing.lock().unwrap() = on;
        self.send(Do::Play(on));
    }
    pub fn seek(&self, to: f64) {
        self.send(Do::Seek(to));
    }
    /// One picture on or back.
    pub fn step(&self, by: i32) {
        *self.shared.playing.lock().unwrap() = false;
        self.send(Do::Step(by));
    }
    pub fn set_speed(&self, s: f64) {
        self.send(Do::Speed(s.clamp(0.25, 4.0)));
    }
    /// Up to 1 is the volume in Windows, beyond that the sound is made louder.
    pub fn set_volume(&self, v: f32) {
        self.send(Do::Volume(v));
    }
    pub fn set_tone(&self, t: Tone) {
        self.send(Do::Tone(t));
    }
    pub fn set_track(&self, t: usize) {
        self.send(Do::Track(t));
    }
    /// The song that follows without a gap.
    pub fn set_next(&self, p: Option<PathBuf>) {
        self.send(Do::Next(p));
    }
    pub fn set_repeat(&self, part: Option<(f64, f64)>) {
        self.send(Do::Repeat(part));
    }

    pub fn is_playing(&self) -> bool {
        *self.shared.playing.lock().unwrap()
    }
    pub fn info(&self) -> Info {
        self.shared.info.lock().unwrap().clone()
    }
    pub fn events(&self) -> Vec<Event> {
        std::mem::take(&mut self.shared.events.lock().unwrap())
    }
    pub fn position(&self) -> f64 {
        let p = self.shared.anchor.lock().unwrap().now();
        let d = self.shared.info.lock().unwrap().duration;
        if d > 0.0 { p.clamp(0.0, d) } else { p.max(0.0) }
    }

    /// Hands over the picture that is due, if it is another one than `shown`. Also says how long until the one after.
    pub fn frame(&self, shown: &mut u64, show: impl FnOnce(&Frame)) -> Option<Duration> {
        let anchor = *self.shared.anchor.lock().unwrap();
        let now = anchor.now();
        let a = self.shared.advance(now);
        if let Some((n, f)) = a.frames.front().filter(|(n, _)| n != shown) {
            *shown = *n;
            show(f);
        }
        let next = a.frames.get(1).filter(|_| anchor.running)?;
        Some(Duration::from_secs_f64(((next.1.time - now) / anchor.speed).clamp(0.0, 1.0)))
    }
}

/// Pictures read ahead. Each one occupies the decoder's memory, which it has for a few only.
const AHEAD: usize = 4;

fn read_pictures(s: Arc<Shared>, gpu: Gpu) {
    media::start();
    let mut video: Option<(PathBuf, Video)> = None;
    let mut turn = 0;
    loop {
        let wish = {
            let mut a = s.ahead.lock().unwrap();
            while a.wish.is_none() && (a.frames.len() >= AHEAD || a.ended || a.state == Pictures::None || matches!(a.state, Pictures::Failed(_))) {
                a = s.changed.wait(a).unwrap();
            }
            if a.wish.is_some() {
                turn = s.turn.load(SeqCst);
            }
            a.wish.take()
        };
        let mut state = None;
        if let Some((path, at)) = wish {
            if path.is_none() || video.as_ref().map(|v| &v.0) != path.as_ref() {
                video = None;
            }
            state = match (path, &mut video) {
                (None, _) => Some(Pictures::None),
                (Some(_), Some((_, v))) => v.seek(at).err().map(Pictures::Failed),
                (Some(path), none) => match Video::open(&path, &gpu) {
                    Err(e) => Some(Pictures::Failed(e)),
                    Ok(None) => Some(Pictures::None),
                    Ok(Some(mut v)) => {
                        let mut i = s.info.lock().unwrap();
                        if i.path == path {
                            i.look = Some(v.look);
                            i.duration = i.duration.max(v.duration);
                        }
                        drop(i);
                        let r = if at > 0.0 { v.seek(at).err().map(Pictures::Failed) } else { None };
                        *none = Some((path, v));
                        r
                    }
                },
            };
        }
        let outdated = || s.turn.load(SeqCst) != turn;
        let read = match (&state, &mut video) {
            (None, Some((_, v))) => v.next(outdated),
            _ => Ok(None),
        };
        let mut a = s.ahead.lock().unwrap();
        if outdated() {
            continue;
        }
        match (state, read) {
            (Some(state), _) => a.state = state,
            (None, Ok(Some(f))) => {
                a.count += 1;
                let n = a.count;
                a.frames.push_back((n, f));
                a.state = Pictures::Ready;
            }
            (None, Ok(None)) => {
                a.ended = true;
                a.state = Pictures::Ready;
            }
            // Damaged somewhere in the middle: the sound goes on.
            (None, Err(e)) => {
                crate::note(|| format!("picture: {e}"));
                a.ended = true;
                a.state = if a.frames.is_empty() { Pictures::Failed(e) } else { Pictures::Ready };
            }
        }
        // The window waits for this one: for the first, and for the second when it had to show the first for too long.
        let missed = a.frames.len() <= 2;
        drop(a);
        if missed {
            (s.wake)();
        }
    }
}

/// Which part of a file a stretch of the sound belongs to.
struct Stretch {
    /// Pairs written before it.
    start: f64,
    media: f64,
    /// Not the file that is being heard, but the one after it.
    next: Option<PathBuf>,
}

struct Engine {
    s: Arc<Shared>,
    out: Option<Output>,
    tried: Instant,
    checked: Instant,
    audio: Option<Audio>,
    /// The file `audio` reads. After the end of the current one this is the next one already.
    reading: PathBuf,
    tempo: Tempo,
    shape: Shape,
    tone: Tone,
    volume: f32,
    speed: f64,
    playing: bool,
    open: bool,
    /// Processed and waiting for room.
    waiting: Vec<f32>,
    /// Quiet end of the last piece. It is left out if a song follows here.
    quiet: Vec<f32>,
    written: f64,
    stretches: VecDeque<Stretch>,
    /// The media time that should come next.
    expected: f64,
    silent_start: bool,
    sound_over: bool,
    told_end: bool,
    /// Playing starts when there is sound and a picture, or at this time.
    starting: Option<Instant>,
    /// The sound card is running.
    running: bool,
    opening: bool,
    seek: Option<f64>,
    last_seek: Instant,
    next: Option<PathBuf>,
    repeat: Option<(f64, f64)>,
    /// The sound has to be fetched again, because the picture was moved alone.
    stale: bool,
}

impl Engine {
    fn new(s: Arc<Shared>) -> Self {
        let long_ago = Instant::now().checked_sub(Duration::from_secs(60)).unwrap_or_else(Instant::now);
        Engine {
            s,
            out: None,
            tried: long_ago,
            checked: Instant::now(),
            audio: None,
            reading: PathBuf::new(),
            tempo: Tempo::default(),
            shape: Shape::new(),
            tone: Tone::default(),
            volume: 1.0,
            speed: 1.0,
            playing: false,
            open: false,
            waiting: vec![],
            quiet: vec![],
            written: 0.0,
            stretches: VecDeque::new(),
            expected: 0.0,
            silent_start: false,
            sound_over: true,
            told_end: false,
            starting: None,
            running: false,
            opening: false,
            seek: None,
            last_seek: long_ago,
            next: None,
            repeat: None,
            stale: false,
        }
    }

    fn run(mut self, told: Receiver<Do>) {
        media::start();
        loop {
            let busy = self.opening || self.seek.is_some() || self.starting.is_some();
            let wait = match (busy, self.playing && self.open) {
                (true, _) => 4,
                (_, true) => 30,
                _ => 60_000,
            };
            match told.recv_timeout(Duration::from_millis(wait)) {
                Ok(d) => {
                    self.obey(d);
                    while let Ok(d) = told.try_recv() {
                        self.obey(d);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.work();
        }
    }

    fn here(&self) -> f64 {
        self.s.anchor.lock().unwrap().now()
    }

    fn hold(&self, media: f64) {
        *self.s.anchor.lock().unwrap() = Anchor { media, at: Instant::now(), speed: self.speed, running: false };
    }

    fn obey(&mut self, d: Do) {
        match d {
            Do::Open { path, at, play, track } => self.open(path, at, play, track),
            Do::Close => {
                self.silence();
                (self.audio, self.open, self.opening, self.seek, self.next, self.repeat) = (None, false, false, None, None, None);
                *self.s.info.lock().unwrap() = Info::default();
                self.s.wish(None, 0.0);
                self.hold(0.0);
            }
            Do::Play(on) if on != self.playing => {
                let here = self.here();
                self.playing = on;
                if !on {
                    if let Some(o) = &self.out {
                        o.stop();
                    }
                    self.running = false;
                    self.starting = None;
                    self.hold(here);
                } else if self.told_end {
                    self.jump(0.0);
                } else {
                    if self.stale {
                        self.restart_sound(here);
                    }
                    self.get_ready();
                }
            }
            Do::Play(_) => {}
            Do::Seek(to) => self.seek = Some(to.max(0.0)),
            Do::Step(by) => self.step(by),
            Do::Speed(v) if v != self.speed => {
                let here = self.here();
                self.speed = v;
                self.hold(here);
                if self.open {
                    self.restart_sound(here);
                    self.get_ready();
                }
            }
            Do::Speed(_) => {}
            Do::Volume(v) => {
                self.volume = v;
                self.shape.set(&self.tone, v.max(1.0));
                if let Some(o) = &self.out {
                    o.set_volume(v);
                }
            }
            Do::Tone(t) => {
                self.tone = t;
                self.shape.set(&self.tone, self.volume.max(1.0));
            }
            Do::Track(t) => {
                let (path, here) = (self.s.info.lock().unwrap().path.clone(), self.here());
                if let Ok(Some(a)) = Audio::open(&path, t) {
                    self.s.info.lock().unwrap().track = t;
                    (self.audio, self.reading) = (Some(a), path);
                    self.restart_sound(here);
                    self.hold(here);
                    self.get_ready();
                }
            }
            Do::Next(p) => self.next = p,
            Do::Repeat(r) => self.repeat = r,
        }
    }

    fn open(&mut self, path: PathBuf, at: f64, play: bool, track: usize) {
        self.silence();
        self.hold(at);
        (self.playing, self.open, self.opening, self.told_end) = (play, true, true, false);
        (self.seek, self.next, self.repeat, self.stale) = (None, None, None, false);
        *self.s.info.lock().unwrap() = Info { path: path.clone(), track, ..Default::default() };
        // Both readers open the file at the same time.
        self.s.wish(Some(path.clone()).filter(|p| !is_song(p)), at);
        self.last_seek = Instant::now();
        self.audio = Audio::open(&path, track).unwrap_or_else(|e| {
            crate::note(|| format!("sound: {e}"));
            None
        });
        self.reading = path;
        if let Some(a) = &self.audio {
            let mut i = self.s.info.lock().unwrap();
            i.duration = i.duration.max(a.duration);
            i.tracks = a.tracks.clone();
        }
        self.shape.forget_volume();
        self.restart_sound(at);
        self.get_ready();
    }

    /// Nothing more is heard of what was written.
    fn silence(&mut self) {
        if let Some(o) = &self.out {
            o.clear();
        }
        self.running = false;
        self.starting = None;
        self.waiting.clear();
        self.quiet.clear();
        self.tempo.clear();
        self.stretches.clear();
        self.written = 0.0;
    }

    /// Read the sound from `at` on.
    fn restart_sound(&mut self, at: f64) {
        self.silence();
        let path = self.s.info.lock().unwrap().clone();
        if self.reading != path.path {
            // The next song was being read already.
            self.audio = Audio::open(&path.path, path.track).ok().flatten();
            self.reading = path.path;
        }
        self.sound_over = match &mut self.audio {
            Some(a) => at > 0.0 && a.seek(at).is_err() || at == 0.0 && self.expected != 0.0 && a.seek(0.0).is_err(),
            None => true,
        };
        (self.expected, self.silent_start, self.stale, self.told_end) = (at, false, false, false);
        self.stretches.push_back(Stretch { start: 0.0, media: at, next: None });
    }

    fn get_ready(&mut self) {
        if self.playing && self.open {
            self.starting = Some(Instant::now() + Duration::from_millis(1500));
        }
    }

    fn jump(&mut self, to: f64) {
        let path = self.s.info.lock().unwrap().path.clone();
        let duration = self.s.info.lock().unwrap().duration;
        // The very end would only end it.
        let to = if duration > 0.0 { to.min((duration - 0.1).max(0.0)) } else { to };
        self.last_seek = Instant::now();
        self.s.wish(Some(path).filter(|p| !is_song(p)), to);
        self.restart_sound(to);
        self.hold(to);
        self.get_ready();
        (self.s.wake)();
    }

    fn step(&mut self, by: i32) {
        let here = self.here();
        self.playing = false;
        self.silence();
        self.hold(here);
        self.stale = true;
        let a = self.s.advance(here);
        let Some((time, length)) = a.frames.front().map(|(_, f)| (f.time, f.length)) else { return };
        let next = a.frames.get(1).map(|(_, f)| f.time);
        drop(a);
        match (by > 0, next) {
            (true, Some(t)) => self.hold(t),
            (true, None) => {}
            (false, _) if time > 0.0 => {
                let to = (time - length * 0.5).max(0.0);
                let path = self.s.info.lock().unwrap().path.clone();
                self.s.wish(Some(path), to);
                self.hold(to);
            }
            _ => {}
        }
        (self.s.wake)();
    }

    fn work(&mut self) {
        if !self.open {
            return;
        }
        let state = self.s.ahead.lock().unwrap().state.clone();
        // While the user drags, each picture is waited for, so that there is something to see.
        if let Some(to) = self.seek.filter(|_| state != Pictures::Pending || self.last_seek.elapsed() > Duration::from_millis(400)) {
            self.seek = None;
            self.jump(to);
            return;
        }
        if self.opening && state != Pictures::Pending {
            self.opening = false;
            match state {
                Pictures::Failed(_) | Pictures::None if self.audio.is_none() => {
                    let why = match state {
                        Pictures::Failed(e) => e,
                        _ => Audio::open(&self.reading, 0).err().unwrap_or_else(|| "There is no sound or picture in this file".into()),
                    };
                    (self.open, self.playing) = (false, false);
                    *self.s.playing.lock().unwrap() = false;
                    self.s.tell(Event::Failed(why));
                    return;
                }
                _ => self.s.tell(Event::Opened),
            }
        }
        if !self.playing {
            return;
        }
        if let Err(e) = self.feed() {
            crate::note(|| format!("sound card: {e}"));
            self.lose_output();
        }
        if let Some(until) = self.starting {
            let sound = self.sound_over || self.out.is_none() || self.written >= RATE as f64 / 20.0;
            if Instant::now() < until && !(sound && state != Pictures::Pending) {
                return;
            }
            self.starting = None;
            self.s.anchor.lock().unwrap().at = Instant::now();
            self.s.anchor.lock().unwrap().running = true;
            if let Some(o) = self.out.as_ref().filter(|_| self.audio.is_some()) {
                self.running = o.start().is_ok();
            }
        }
        self.keep_time();
        if self.checked.elapsed() > Duration::from_secs(1) {
            self.checked = Instant::now();
            if self.out.as_ref().is_some_and(Output::is_outdated) {
                self.lose_output();
            }
        }
    }

    /// Another device takes over at the same place.
    fn lose_output(&mut self) {
        let here = self.here();
        (self.out, self.running) = (None, false);
        self.hold(here);
        self.restart_sound(here);
        self.get_ready();
    }

    fn feed(&mut self) -> windows::core::Result<()> {
        if self.audio.is_none() {
            return Ok(());
        }
        if self.out.is_none() {
            // Without a sound card the picture goes on, and now and then we look for one.
            if self.tried.elapsed() < Duration::from_secs(2) {
                return Ok(());
            }
            self.tried = Instant::now();
            let o = Output::open()?;
            o.set_volume(self.volume);
            self.out = Some(o);
            let here = self.here();
            if self.written > 0.0 || here != self.expected {
                self.restart_sound(here);
            }
            if self.starting.is_none() {
                self.hold(here);
                self.get_ready();
            }
        }
        loop {
            if !self.waiting.is_empty() {
                let n = self.out.as_ref().expect("opened above").write(&self.waiting)?;
                self.written += n as f64;
                self.waiting.drain(..n * 2);
                if !self.waiting.is_empty() {
                    return Ok(());
                }
            }
            if self.sound_over {
                return Ok(());
            }
            self.read_sound();
        }
    }

    fn read_sound(&mut self) {
        let Some(a) = &mut self.audio else { return };
        let read = a.next().unwrap_or_else(|e| {
            crate::note(|| format!("sound: {e}"));
            None
        });
        let Some(mut pcm) = read else { return self.sound_ends() };
        if self.silent_start {
            trim_start(&mut pcm.samples);
            if pcm.samples.is_empty() {
                // At most a fifth of a second. More is meant to be silent.
                self.silent_start = pcm.time < 0.2;
                return;
            }
            self.silent_start = false;
            self.expected = pcm.time;
        }
        // Some files have holes, and some only find the place roughly.
        if (pcm.time - self.expected).abs() > 0.05 {
            let next = self.stretches.back().and_then(|s| s.next.clone());
            let start = self.written + self.waiting.len() as f64 / 2.0;
            self.stretches.push_back(Stretch { start, media: pcm.time, next });
        }
        self.expected = pcm.time + pcm.samples.len() as f64 / 2.0 / RATE as f64;
        if self.next.is_some() {
            let loud = pcm.samples.iter().rposition(|s| s.abs() > 0.0005).map_or(0, |i| i / 2 * 2 + 2);
            let end = pcm.samples.split_off(loud.min(pcm.samples.len()));
            if loud > 0 || self.quiet.len() > RATE as usize / 2 {
                let all = std::mem::replace(&mut self.quiet, end);
                pcm.samples.splice(0..0, all);
            } else {
                self.quiet.extend(end);
            }
        } else if !self.quiet.is_empty() {
            pcm.samples.splice(0..0, std::mem::take(&mut self.quiet));
        }
        let from = self.waiting.len();
        if self.speed == 1.0 {
            self.waiting.append(&mut pcm.samples);
        } else {
            self.tempo.process(&pcm.samples, self.speed, &mut self.waiting);
        }
        self.shape.process(&mut self.waiting[from..]);
    }

    fn sound_ends(&mut self) {
        self.quiet.clear();
        self.sound_over = true;
        let alone = self.s.ahead.lock().unwrap().state == Pictures::None;
        // One song ahead is enough.
        let free = self.stretches.iter().all(|s| s.next.is_none());
        let Some(next) = self.next.clone().filter(|p| alone && free && is_song(p)) else { return };
        if let Ok(Some(a)) = Audio::open(&next, 0) {
            self.next = None;
            let start = self.written + self.waiting.len() as f64 / 2.0;
            crate::note(|| format!("the next song starts after {:.3} s", start / RATE as f64));
            self.stretches.push_back(Stretch { start, media: 0.0, next: Some(next.clone()) });
            (self.audio, self.reading) = (Some(a), next);
            (self.expected, self.silent_start, self.sound_over) = (0.0, true, false);
        }
    }

    fn keep_time(&mut self) {
        let played = self.out.as_ref().filter(|_| self.running).and_then(|o| o.played().ok());
        if let Some(played) = played {
            while self.stretches.get(1).is_some_and(|s| s.start <= played) {
                let before = self.stretches.pop_front().expect("there are two");
                let now = &self.stretches[0];
                if now.next.is_some() && before.next != now.next {
                    let a = self.audio.as_ref();
                    *self.s.info.lock().unwrap() = Info {
                        path: now.next.clone().expect("just checked"),
                        duration: a.map_or(0.0, |a| a.duration),
                        tracks: a.map(|a| a.tracks.clone()).unwrap_or_default(),
                        ..Default::default()
                    };
                    // From here on it is the current one.
                    self.stretches.iter_mut().for_each(|s| s.next = None);
                    self.repeat = None;
                    self.s.tell(Event::Advanced);
                }
            }
            let heard_all = self.sound_over && self.waiting.is_empty() && played + 1.0 >= self.written;
            if heard_all {
                // A picture that is longer than its sound goes on alone.
                self.running = false;
            } else if let Some(s) = self.stretches.front() {
                let media = s.media + (played - s.start).max(0.0) / RATE as f64 * self.speed;
                let mut a = self.s.anchor.lock().unwrap();
                let off = media - a.now();
                // The sound card counts in steps. Following them slowly keeps the picture even.
                let media = if off.abs() > 0.08 { media } else { a.now() + off * 0.15 };
                *a = Anchor { media, at: Instant::now(), speed: self.speed, running: true };
            }
        }
        let now = self.here();
        if let Some((a, b)) = self.repeat {
            if now >= b {
                return self.jump(a);
            }
        }
        let a = self.s.advance(now);
        let seen_all = match a.state {
            Pictures::Pending => false,
            Pictures::Ready => a.ended && a.frames.back().is_none_or(|(_, f)| now >= f.time + f.length),
            _ => true,
        };
        drop(a);
        let silent = self.audio.is_none() || self.out.is_none() || (self.sound_over && !self.running && self.waiting.is_empty());
        let over = self.s.info.lock().unwrap().duration;
        // Without a sound card a song still takes its time.
        let heard = silent && (self.out.is_some() || self.audio.is_none() || now >= over);
        if seen_all && heard && !self.told_end && self.starting.is_none() {
            self.told_end = true;
            self.playing = false;
            *self.s.playing.lock().unwrap() = false;
            self.silence();
            self.hold(now);
            self.s.tell(Event::Ended);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// Made by ffmpeg once, and then kept.
    fn file(name: &str, args: &[&str]) -> PathBuf {
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let folder = std::env::temp_dir().join("kinoro-tests");
        std::fs::create_dir_all(&folder).unwrap();
        let p = folder.join(name);
        if !p.exists() {
            let ok = Command::new(crate::ffmpeg::find().expect("the tests need ffmpeg")).args(["-y", "-v", "error"]).args(args).arg(&p).status();
            assert!(ok.unwrap().success());
        }
        p
    }
    const PICTURE: &str = "testsrc2=s=640x360:r=30:d=4";

    fn player() -> Player {
        media::start();
        let p = Player::new(Gpu::new().unwrap(), || {});
        p.set_volume(0.0);
        p
    }

    fn wait(p: &Player, most: f64, what: impl Fn(&Player) -> bool) -> bool {
        let t = Instant::now();
        while t.elapsed().as_secs_f64() < most {
            if what(p) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    fn event(p: &Player, most: f64) -> Option<Event> {
        let found = Mutex::new(None);
        wait(p, most, |p| {
            let mut f = found.lock().unwrap();
            *f = p.events().into_iter().next();
            f.is_some()
        });
        found.into_inner().unwrap()
    }

    fn picture_time(p: &Player) -> Option<f64> {
        let mut t = None;
        p.frame(&mut 0, |f| t = Some(f.time));
        t
    }

    #[test]
    fn without_sound_the_picture_still_moves_and_ends() {
        let f = file("silent.mp4", &["-f", "lavfi", "-i", PICTURE, "-t", "1.5"]);
        let p = player();
        p.open(&f, 0.0, true, 0);
        assert_eq!(event(&p, 5.0), Some(Event::Opened));
        assert!(wait(&p, 3.0, |p| p.position() > 0.5 && picture_time(p).is_some_and(|t| (t - p.position()).abs() < 0.1)));
        assert_eq!(event(&p, 3.0), Some(Event::Ended));
        assert!(!p.is_playing());
    }

    #[test]
    fn of_many_seeks_the_last_one_counts() {
        let f = file("both.mp4", &["-f", "lavfi", "-i", PICTURE, "-f", "lavfi", "-i", "sine=440:d=4"]);
        let p = player();
        p.open(&f, 0.0, false, 0);
        for i in 0..50 {
            p.seek(i as f64 / 20.0);
        }
        p.seek(3.0);
        assert!(wait(&p, 3.0, |p| picture_time(p).is_some_and(|t| (t - 3.0).abs() < 0.04)), "{:?}", picture_time(&p));
        std::thread::sleep(Duration::from_millis(300));
        assert!((picture_time(&p).unwrap() - 3.0).abs() < 0.04);
        p.step(1);
        assert!(wait(&p, 1.0, |p| picture_time(p).is_some_and(|t| t > 3.02 && t < 3.06)), "{:?}", picture_time(&p));
        p.step(-1);
        assert!(wait(&p, 1.0, |p| picture_time(p).is_some_and(|t| (t - 3.0).abs() < 0.02)), "{:?}", picture_time(&p));
    }

    #[test]
    fn double_speed_takes_half_the_time() {
        let f = file("long.mp3", &["-f", "lavfi", "-i", "sine=440:d=12"]);
        let p = player();
        p.set_speed(2.0);
        p.open(&f, 0.0, true, 0);
        // A sound card that was asleep needs a moment first.
        assert!(wait(&p, 5.0, |p| p.position() > 3.0));
        let (t, from) = (Instant::now(), p.position());
        std::thread::sleep(Duration::from_millis(1000));
        let speed = (p.position() - from) / t.elapsed().as_secs_f64();
        assert!((speed - 2.0).abs() < 0.15, "{speed}");
    }

    #[test]
    fn the_next_song_follows_without_a_gap() {
        media::start();
        if Output::open().is_err() {
            return; // computers that only build have no sound card
        }
        let one = file("one.mp3", &["-f", "lavfi", "-i", "sine=440:d=1.5"]);
        let two = file("two.mp3", &["-f", "lavfi", "-i", "sine=440:d=1.5"]);
        let p = player();
        p.open(&one, 0.0, true, 0);
        p.set_next(Some(two.clone()));
        assert_eq!(event(&p, 5.0), Some(Event::Opened));
        assert!(wait(&p, 3.0, |p| p.position() > 0.1));
        let t = Instant::now();
        assert_eq!(event(&p, 5.0), Some(Event::Advanced));
        assert_eq!(p.info().path, two);
        assert_eq!(event(&p, 5.0), Some(Event::Ended));
        assert!(t.elapsed().as_secs_f64() < 3.2, "{:?}", t.elapsed());
    }

    #[test]
    fn going_back_after_the_next_song_was_read_stays_in_this_one() {
        let one = file("one.mp3", &["-f", "lavfi", "-i", "sine=440:d=1.5"]);
        let two = file("two.mp3", &["-f", "lavfi", "-i", "sine=440:d=1.5"]);
        let p = player();
        p.open(&one, 0.0, true, 0);
        p.set_next(Some(two));
        assert!(wait(&p, 4.0, |p| p.position() > 1.3));
        p.seek(0.2);
        assert!(wait(&p, 1.0, |p| p.position() < 0.5));
        assert_eq!(p.info().path, one);
    }

    #[test]
    fn damaged_files_say_so_and_the_player_goes_on() {
        let bad = std::env::temp_dir().join("kinoro-tests-bad.mp4");
        std::fs::write(&bad, b"this is not a video").unwrap();
        let p = player();
        p.open(&bad, 0.0, true, 0);
        assert!(matches!(event(&p, 8.0), Some(Event::Failed(_))));
        let odd = file("odd %20 #1 اردو 'q'.mp4", &["-f", "lavfi", "-i", PICTURE, "-t", "1"]);
        p.open(&odd, 0.0, true, 0);
        assert_eq!(event(&p, 5.0), Some(Event::Opened));
    }

    #[test]
    fn a_part_repeats() {
        let f = file("silent.mp4", &["-f", "lavfi", "-i", PICTURE, "-t", "1.5"]);
        let p = player();
        p.open(&f, 0.0, true, 0);
        p.set_repeat(Some((0.2, 0.6)));
        assert_eq!(event(&p, 5.0), Some(Event::Opened));
        assert_eq!(event(&p, 2.5), None);
        assert!(p.position() < 0.8);
    }
}
