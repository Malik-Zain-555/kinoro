//! What the program is doing: the file that plays, the queue, subtitles, keys. The screens are in `home` and `watch`.

use crate::{
    ffmpeg,
    gpu::Gpu,
    keep,
    library::{self, Library, Pic},
    net::{self, News},
    paint::{self, Painter},
    pics::{Pics, Preview},
    player::{is_song, Event, Player},
    queue::Queue,
    settings::{Playlist, Settings},
    speech::{self, Getting, Making, Stage},
    subs::{self, Line},
    widgets::{self, clock},
    win, Told,
};
use egui::{Context, Key, Modifiers, TextureHandle, Ui};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// What only the window can do.
#[derive(Debug, PartialEq)]
pub enum Wish {
    Full(bool),
    Mini(bool),
    Title(String),
    Drag,
    /// The song in the small player of Windows.
    Song(String, String),
    State,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tab {
    Songs,
    Albums,
    Artists,
    Videos,
    Playlists,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Side {
    Queue,
    Equalizer,
    Words,
}

/// How the picture fills the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fit {
    Whole,
    Fill,
    Stretch,
}

#[derive(Clone, PartialEq)]
pub enum Source {
    Beside(PathBuf),
    /// Number among the subtitles in the file.
    Inside(usize),
    /// Being made right now.
    Made,
}

pub struct Subtitle {
    pub name: String,
    pub source: Source,
}

fn being_made() -> Subtitle {
    Subtitle { name: "English, being made".into(), source: Source::Made }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Sleep {
    At(Instant),
    AfterThis,
}

/// Results of other threads, for the file with this number.
#[derive(Default)]
struct Found {
    subtitles: Vec<(u64, Vec<Subtitle>)>,
    lines: Vec<(u64, Vec<Line>)>,
    words: Vec<(u64, Vec<Line>)>,
}

pub struct App {
    pub player: Player,
    pub queue: Queue,
    pub lib: Arc<Library>,
    pub settings: Settings,
    saved: Instant,
    unsaved: bool,
    pub watching: bool,
    pub tab: Tab,
    /// The album, artist or playlist that is open.
    pub group: Option<String>,
    pub search: String,
    pub focus_search: bool,
    pub side: Option<Side>,
    pub current: Option<PathBuf>,
    pub title: String,
    pub artist: String,
    /// Goes up with every file, so that late answers about another one are not used.
    number: u64,
    /// The mouse button went down while a menu was open. That click only closes the menu.
    pub closing_menu: bool,
    /// Go on with the next one by itself.
    auto: bool,
    failed: usize,
    pub over: bool,
    pub speed: f64,
    pub muted: bool,
    pub fit: Fit,
    pub part: (Option<f64>, Option<f64>),
    pub sleep: Option<Sleep>,
    pub subtitles: Vec<Subtitle>,
    pub chosen: Option<usize>,
    lines: Vec<Line>,
    pub delay: f64,
    pub words: Vec<Line>,
    pub making: Option<Making>,
    /// Asking before the big download.
    pub asking: bool,
    pub getting: Option<Getting>,
    /// Once per start is enough.
    got: bool,
    /// Only the installed player downloads by itself, not the file that is just being tried.
    may_get: bool,
    /// In the middle of the installation, and since when: the question about subtitles.
    pub installing: Option<Instant>,
    /// The place the maker of subtitles knows about.
    told_place: f64,
    found: Arc<Mutex<Found>>,
    pub full: bool,
    pub mini: bool,
    pub moved: Instant,
    /// The controls are on screen.
    pub controls: bool,
    /// What was on screen with the last picture: words, tenths of a second, shape of the video, playing.
    drawn: (String, u64, Option<(f32, u32)>, bool),
    pub toast: Option<(String, Instant)>,
    pub wishes: Vec<Wish>,
    pics: Pics,
    textures: HashMap<PathBuf, Option<TextureHandle>>,
    asked: HashMap<PathBuf, Instant>,
    preview: Preview,
    pub preview_at: Option<f64>,
    pub has_preview: bool,
    remembered: Instant,
    wake: Arc<dyn Fn() + Send + Sync>,
    pub news: Arc<Mutex<News>>,
    pub install_problem: Option<String>,
}

impl App {
    pub fn new(ctx: &Context, gpu: &Gpu, player: Player, settings: Settings) -> App {
        crate::fonts::install(ctx);
        widgets::style(ctx);
        player.set_volume(settings.volume);
        player.set_tone(settings.tone.clone());
        let c = ctx.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || c.request_repaint());
        App {
            queue: Queue::new(settings.shuffle, settings.repeat),
            lib: Arc::default(),
            saved: Instant::now(),
            unsaved: false,
            watching: false,
            tab: Tab::Songs,
            group: None,
            search: String::new(),
            focus_search: false,
            side: None,
            current: None,
            title: String::new(),
            artist: String::new(),
            number: 0,
            closing_menu: false,
            auto: false,
            failed: 0,
            over: false,
            speed: 1.0,
            muted: false,
            fit: Fit::Whole,
            part: (None, None),
            sleep: None,
            subtitles: vec![],
            chosen: None,
            lines: vec![],
            delay: 0.0,
            words: vec![],
            making: None,
            asking: false,
            getting: None,
            got: false,
            may_get: Settings::is_separate() || crate::install::is_installed_copy(),
            installing: None,
            told_place: 0.0,
            found: Arc::default(),
            full: false,
            mini: false,
            moved: Instant::now(),
            controls: true,
            drawn: Default::default(),
            toast: None,
            wishes: vec![],
            pics: Pics::new(gpu.clone(), wake.clone()),
            textures: HashMap::new(),
            asked: HashMap::new(),
            preview: Preview::new(gpu.clone(), wake.clone()),
            preview_at: None,
            has_preview: false,
            remembered: Instant::now(),
            wake,
            news: Arc::default(),
            install_problem: None,
            settings,
            player,
        }
    }

    pub fn look_through_folders(&self) {
        let wake = self.wake.clone();
        self.lib.scan(self.settings.folders.clone(), move || wake());
    }

    pub fn ask_the_internet(&self) {
        if !Settings::is_separate() {
            net::start(self.news.clone(), Settings::load, self.wake.clone());
        }
    }

    pub fn change(&mut self, f: impl FnOnce(&mut Settings)) {
        f(&mut self.settings);
        self.unsaved = true;
    }

    pub fn say(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
    }

    pub fn is_video(&self) -> bool {
        self.current.as_ref().is_some_and(|p| !is_song(p))
    }

    // ---- files

    /// Files from outside: dropped, "Open with", or the open dialog.
    pub fn open(&mut self, given: &[PathBuf]) {
        let files = library::gather(given);
        match files.as_slice() {
            [] if given.is_empty() => {}
            [] => self.say("There is nothing to play in there"),
            [one] => {
                let all = library::neighbours(one);
                let at = all.iter().position(|p| p == one).unwrap_or(0);
                self.play_list(all, at);
                // The next episode is there, but does not start by itself.
                self.auto = is_song(one);
                self.follow();
            }
            _ => self.play_list(files, 0),
        }
    }

    pub fn choose_files(&mut self) {
        let kinds: Vec<&str> = crate::player::kinds().collect();
        if let Some(files) = rfd::FileDialog::new().add_filter("Videos and songs", &kinds).add_filter("All files", &["*"]).pick_files() {
            self.open(&files);
        }
    }

    pub fn play_list(&mut self, files: Vec<PathBuf>, first: usize) {
        self.queue.set(files, first);
        self.auto = true;
        self.failed = 0;
        if let Some(p) = self.queue.current().map(Path::to_path_buf) {
            self.start(p);
        }
    }

    pub fn start(&mut self, path: PathBuf) {
        self.remember();
        let video = !is_song(&path);
        let at = if video { self.settings.stopped_at(&path) } else { 0.0 };
        self.player.open(&path, at, true, 0);
        if at > 0.0 {
            self.say(format!("Going on at {}", clock(at)));
        }
        self.watching = video || self.watching;
        self.now_playing(path);
        self.follow();
    }

    /// Everything that belongs to the file that has just started.
    fn now_playing(&mut self, path: PathBuf) {
        self.number += 1;
        (self.over, self.part, self.delay, self.has_preview, self.preview_at) = (false, (None, None), 0.0, false, None);
        (self.subtitles, self.chosen, self.lines, self.words, self.asking) = (vec![], None, vec![], vec![], false);
        let known = self.lib.items().iter().find(|i| i.path == path).cloned();
        let i = known.unwrap_or_else(|| library::read(path.clone(), 0, 0));
        (self.title, self.artist) = (i.title, i.artist);
        self.wishes.push(Wish::Title(format!("{} - Swoop Player", self.title)));
        self.wishes.push(Wish::Song(self.title.clone(), self.artist.clone()));
        let (found, wake, number, p) = (self.found.clone(), self.wake.clone(), self.number, path.clone());
        std::thread::spawn(move || {
            if is_song(&p) {
                let words = subs::lyrics(&library::words_of(&p));
                found.lock().unwrap().words.push((number, words));
            } else {
                keep::clean(&p);
                let mut all: Vec<Subtitle> = subs::beside(&p)
                    .into_iter()
                    .map(|(l, p)| Subtitle { name: if l.is_empty() { "File next to the video".into() } else { win::language(&l) }, source: Source::Beside(p) })
                    .collect();
                for (n, t) in ffmpeg::probe(&p).map(|p| p.subtitles).unwrap_or_default() {
                    let language = if t.language.is_empty() { format!("Subtitles {}", n + 1) } else { win::language(&t.language) };
                    let name = if t.name.is_empty() || t.name == language { language } else { format!("{language}, {}", t.name) };
                    all.push(Subtitle { name, source: Source::Inside(n) });
                }
                found.lock().unwrap().subtitles.push((number, all));
            }
            wake();
        });
        self.current = Some(path);
    }

    /// Tell the player what comes next, so that songs follow without a gap.
    pub fn follow(&mut self) {
        let next = self.queue.peek().map(Path::to_path_buf);
        let may = self.auto && self.sleep != Some(Sleep::AfterThis) && !self.is_video();
        self.player.set_next(next.filter(|n| may && is_song(n)));
    }

    pub fn skip(&mut self, by: i32) {
        // Back goes to the start first, as everywhere.
        if by < 0 && self.player.position() > 4.0 {
            return self.seek(0.0);
        }
        match if by > 0 { self.queue.next(true) } else { self.queue.previous() } {
            Some(p) => self.start(p),
            None if by < 0 => self.seek(0.0),
            None => self.say("This is the last one"),
        }
    }

    pub fn jump_to(&mut self, item: usize) {
        if let Some(p) = self.queue.jump(item) {
            self.auto = true;
            self.start(p);
        }
    }

    pub fn toggle(&mut self) {
        if self.current.is_none() {
            return;
        }
        let on = !self.player.is_playing();
        self.over = false;
        self.player.play(on);
        self.wishes.push(Wish::State);
        if !on {
            self.remember();
        }
    }

    pub fn seek(&mut self, to: f64) {
        if self.over {
            self.over = false;
            self.player.play(true);
        }
        self.player.seek(to);
        self.wishes.push(Wish::State);
    }

    pub fn seek_by(&mut self, by: f64) {
        self.seek((self.player.position() + by).max(0.0));
        self.say(format!("{} {} s", if by < 0.0 { "Back" } else { "Forward" }, by.abs()));
    }

    /// Keep the place in a video for the next time.
    pub fn remember(&mut self) {
        self.remembered = Instant::now();
        let Some(p) = self.current.clone().filter(|_| self.is_video()) else { return };
        let (at, of) = (self.player.position(), self.player.info().duration);
        if self.over {
            self.change(|s| s.remember(&p, of, of));
        } else if of > 0.0 && at > 0.0 {
            self.change(|s| s.remember(&p, at, of));
        }
    }

    pub fn set_volume(&mut self, v: f32) {
        self.muted = false;
        self.change(|s| s.volume = v.clamp(0.0, 1.5));
        self.player.set_volume(self.settings.volume);
    }

    pub fn mute(&mut self) {
        self.muted = !self.muted;
        self.player.set_volume(if self.muted { 0.0 } else { self.settings.volume });
    }

    pub fn set_speed(&mut self, v: f64) {
        self.speed = ((v * 20.0).round() / 20.0).clamp(0.25, 4.0);
        self.player.set_speed(self.speed);
        self.say(format!("Speed {}x", self.speed));
    }

    /// First the start of a part, then its end, then no part.
    pub fn mark_part(&mut self) {
        let now = self.player.position();
        self.part = match self.part {
            (None, _) => {
                self.say("Repeat from here. Press B again at the end");
                (Some(now), None)
            }
            (Some(a), None) if now > a + 0.1 => {
                self.say(format!("Repeating {} to {}", clock(a), clock(now)));
                (Some(a), Some(now))
            }
            _ => {
                self.say("No repeating");
                (None, None)
            }
        };
        self.player.set_repeat(self.part.0.zip(self.part.1));
    }

    pub fn cycle_fit(&mut self) {
        let (fit, name) = match self.fit {
            Fit::Whole => (Fit::Fill, "Fill the window"),
            Fit::Fill => (Fit::Stretch, "Stretch"),
            Fit::Stretch => (Fit::Whole, "Whole picture"),
        };
        self.fit = fit;
        self.say(name);
    }

    pub fn set_sleep(&mut self, s: Option<Sleep>) {
        self.sleep = s;
        self.follow();
        self.say(match s {
            None => "No sleep timer".into(),
            Some(Sleep::AfterThis) => "Stops after this one".to_string(),
            Some(Sleep::At(t)) => format!("Stops in {} minutes", t.saturating_duration_since(Instant::now()).as_secs_f64().div_euclid(60.0) as u64 + 1),
        });
    }

    // ---- subtitles

    pub fn choose_subtitle(&mut self, n: Option<usize>) {
        self.chosen = n;
        self.lines.clear();
        self.change(|s| s.subtitles = n.is_some());
        let Some(source) = n.and_then(|n| self.subtitles.get(n)).map(|s| s.source.clone()) else { return };
        if source == Source::Made {
            self.lines = self.making.as_ref().map(Making::lines).unwrap_or_default();
            return;
        }
        let Some(video) = self.current.clone() else { return };
        let (found, wake, number) = (self.found.clone(), self.wake.clone(), self.number);
        std::thread::spawn(move || {
            let lines = match source {
                Source::Beside(p) => subs::read(&p),
                Source::Inside(n) => ffmpeg::subtitles(&video, n).map(|t| subs::parse(&t)).unwrap_or_default(),
                Source::Made => return,
            };
            found.lock().unwrap().lines.push((number, lines));
            wake();
        });
    }

    pub fn add_subtitle_file(&mut self) {
        let Some(p) = rfd::FileDialog::new().add_filter("Subtitles", &["srt", "vtt"]).pick_file() else { return };
        self.subtitles.push(Subtitle { name: library::title_of(&p), source: Source::Beside(p) });
        self.choose_subtitle(Some(self.subtitles.len() - 1));
    }

    fn next_subtitle(&mut self) {
        if self.subtitles.is_empty() {
            return self.say("This video has no subtitles. The button for them can make some");
        }
        let next = match self.chosen {
            None => Some(0),
            Some(n) => Some(n + 1).filter(|n| *n < self.subtitles.len()),
        };
        self.choose_subtitle(next);
        self.say(next.map_or("No subtitles".into(), |n| format!("Subtitles: {}", self.subtitles[n].name)));
    }

    /// Whether making English ones is worth offering.
    pub fn could_make_subtitles(&self) -> bool {
        self.making.is_none() && !self.player.info().tracks.is_empty() && !self.subtitles.iter().any(|s| s.name.starts_with("English"))
    }

    pub fn make_subtitles(&mut self) {
        let (i, Some(file)) = (self.player.info(), self.current.clone()) else { return };
        // The chosen sound, unless only another one is English.
        let english = |t: &crate::media::Track| ["en", "eng"].contains(&t.language.as_str());
        let chosen = i.tracks.get(i.track).is_some_and(|t| english(t) || t.language.is_empty() || t.language == "und");
        let track = if chosen { i.track } else { i.tracks.iter().position(english).unwrap_or(i.track) };
        // The download goes on in there, where the menu shows it.
        self.getting = None;
        self.change(|s| s.speech = Some(true));
        self.told_place = self.player.position();
        self.making = Some(Making::start(&file, track, self.told_place, i.duration, self.wake.clone()));
        self.asking = false;
        self.subtitles.push(being_made());
        self.choose_subtitle(Some(self.subtitles.len() - 1));
        self.say("Making English subtitles. Keep Swoop Player open until they are ready");
    }

    /// Whether the subtitles are for the video that is open.
    pub fn making_for_this(&self) -> bool {
        self.making.as_ref().is_some_and(|m| Some(&m.file) == self.current.as_ref())
    }

    fn shows_made(&self) -> bool {
        self.chosen.and_then(|n| self.subtitles.get(n)).is_some_and(|s| s.source == Source::Made)
    }

    pub fn stop_making(&mut self) {
        self.making = None;
        let Some(n) = self.subtitles.iter().position(|s| s.source == Source::Made) else { return };
        self.subtitles.remove(n);
        match self.chosen {
            Some(c) if c == n => (self.chosen, self.lines) = (None, vec![]),
            Some(c) if c > n => self.chosen = Some(c - 1),
            _ => {}
        }
    }

    /// The download the user said yes to. Also gets the new program after an update.
    fn follow_getting(&mut self) {
        if self.settings.speech != Some(true) {
            self.getting = None;
            return;
        }
        if self.getting.is_none() && self.making.is_none() && (!self.got || !speech::is_here()) && self.installing.is_none() && self.may_get {
            self.getting = Some(Getting::start(self.wake.clone()));
        }
        let Some(r) = self.getting.as_ref().and_then(Getting::ended) else { return };
        let big = self.getting.take().is_some_and(|g| g.part().is_some());
        self.got = true;
        match r {
            Ok(()) if big => self.say("Swoop Player can make English subtitles now"),
            Ok(()) => {}
            Err(why) => {
                // Not again and again without a connection. The next start tries it.
                self.may_get = false;
                if big {
                    self.say(format!("Subtitles: {why}"));
                }
            }
        }
    }

    fn follow_making(&mut self) {
        let (here, at) = (self.making_for_this(), self.player.position());
        let shown = here && self.shows_made();
        let Some(m) = &self.making else { return };
        if here && (at - self.told_place).abs() > 3.0 {
            self.told_place = at;
            m.go_to(at);
        }
        if let Some(l) = shown.then(|| m.new_lines()).flatten() {
            self.lines = l;
        }
        match m.stage() {
            Stage::Done(srt) => {
                if let Some(s) = self.subtitles.iter_mut().find(|s| s.source == Source::Made) {
                    (s.name, s.source) = ("English".into(), Source::Beside(srt));
                }
                let name = self.name_of(&m.file);
                self.making = None;
                self.say(if here { "The English subtitles are ready".into() } else { format!("The English subtitles for {name} are ready") });
            }
            Stage::Failed(why) => {
                self.stop_making();
                self.say(why);
            }
            _ => {}
        }
    }

    pub fn set_delay(&mut self, d: f64) {
        self.delay = (d * 10.0).round() / 10.0;
        self.say(format!("Subtitles {:+.1} s", self.delay));
    }

    pub fn subtitle_now(&self) -> String {
        if self.lines.is_empty() { String::new() } else { subs::at(&self.lines, self.player.position() - self.delay) }
    }

    pub fn track_name(&self, n: usize) -> String {
        let i = self.player.info();
        let Some(t) = i.tracks.get(n) else { return String::new() };
        let language = if t.language.is_empty() || t.language == "und" { format!("Sound {}", n + 1) } else { win::language(&t.language) };
        if t.name.is_empty() || t.name == language { language } else { format!("{language}, {}", t.name) }
    }

    pub fn choose_track(&mut self, n: usize) {
        self.player.set_track(n);
        self.say(format!("Sound: {}", self.track_name(n)));
    }

    // ---- playlists

    pub fn add_to_playlist(&mut self, name: &str, items: &[PathBuf]) {
        let (name, items) = (name.to_string(), items.to_vec());
        self.say(format!("Added to {name}"));
        self.change(|s| match s.playlists.iter_mut().find(|p| p.name == name) {
            Some(p) => p.items.extend(items),
            None => s.playlists.push(Playlist { name, items }),
        });
    }

    pub fn new_playlist_name(&self) -> String {
        let taken = |n: &str| self.settings.playlists.iter().any(|p| p.name == n);
        (1..).map(|i| format!("Playlist {i}")).find(|n| !taken(n)).expect("there is always a next number")
    }

    // ---- pictures

    /// Cover of a song or first look at a video. `None` while it is being made, and if there is none.
    pub fn picture(&mut self, p: &Path) -> Option<TextureHandle> {
        if let Some(t) = self.textures.get(p) {
            return t.clone();
        }
        if !self.asked.contains_key(p) {
            self.asked.insert(p.into(), Instant::now());
            self.pics.ask(p);
        }
        None
    }

    pub fn ask_preview(&mut self, at: f64) {
        if self.preview_at.is_some_and(|b| (b - at).abs() < 0.2) {
            return;
        }
        self.preview_at = Some(at);
        if let Some(p) = self.current.clone().filter(|_| self.is_video()) {
            self.preview.ask(&p, at);
        }
    }

    // ---- every time the window is drawn

    /// Take in what has happened since the last time.
    pub fn update(&mut self, ctx: &Context, painter: &mut Painter) {
        for e in self.player.events() {
            match e {
                Event::Opened => {
                    self.failed = 0;
                    self.wishes.push(Wish::State);
                }
                Event::Failed(why) => self.file_failed(why),
                Event::Advanced => {
                    if let Some(p) = self.queue.next(false) {
                        self.now_playing(p);
                        self.follow();
                        self.wishes.push(Wish::State);
                    }
                }
                Event::Ended => self.ended(),
            }
        }
        self.take_found();
        self.follow_making();
        self.follow_getting();
        let counted = self.news.lock().unwrap().counted.take();
        if counted.is_some() {
            self.change(|s| s.last_counted = counted);
            self.save();
        }
        for (p, pic) in self.pics.take() {
            self.asked.remove(&p);
            // More than fit on a screen. The visible ones load again.
            if self.textures.len() > 120 {
                self.textures.clear();
            }
            let image = match pic {
                Some(Pic::Image(i)) => Some(i),
                Some(Pic::Frame(f)) => {
                    let id = egui::TextureId::User(3);
                    let still = painter.set_picture(id, &f).and_then(|()| painter.still(id, 360)).ok().flatten();
                    painter.drop_picture(id);
                    still
                }
                None => None,
            };
            let texture = image.map(|i| {
                let size = [i.width() as usize, i.height() as usize];
                ctx.load_texture("pic", egui::ColorImage::from_rgba_unmultiplied(size, i.as_raw()), Default::default())
            });
            self.textures.insert(p, texture);
        }
        if let Some(f) = self.preview.take() {
            self.has_preview = painter.set_picture(paint::PREVIEW, &f).is_ok();
        }
        if let Some(Sleep::At(t)) = self.sleep {
            if Instant::now() >= t {
                self.sleep = None;
                self.player.play(false);
                self.say("Good night");
            } else {
                ctx.request_repaint_after(t - Instant::now());
            }
        }
        if self.player.is_playing() && self.remembered.elapsed() > Duration::from_secs(15) {
            self.remember();
        }
        if self.unsaved && self.saved.elapsed() > Duration::from_secs(2) {
            self.save();
        }
        if self.lib.wants_again() {
            self.look_through_folders();
        }
    }

    /// While only the video moves: whether the controls or the words over it have to be drawn anew. Also looks at how
    /// far the time line has come.
    pub fn needs_drawing(&mut self, shape: Option<(f32, u32)>) -> bool {
        let shown = self.controls || self.toast.is_some();
        let now = (self.subtitle_now(), if shown { (self.player.position() * 10.0) as u64 } else { 0 }, shape, self.player.is_playing());
        let changed = now != self.drawn;
        self.drawn = now;
        changed || !self.wishes.is_empty()
    }

    pub fn save(&mut self) {
        (self.unsaved, self.saved) = (false, Instant::now());
        self.settings.save();
    }

    fn take_found(&mut self) {
        let f = std::mem::take(&mut *self.found.lock().unwrap());
        let now = self.number;
        for (_, all) in f.subtitles.into_iter().filter(|(n, _)| *n == now) {
            let made = self.shows_made();
            self.subtitles = all;
            if self.making_for_this() {
                self.subtitles.push(being_made());
            }
            if made {
                self.chosen = Some(self.subtitles.len() - 1);
            } else if self.settings.subtitles && !self.subtitles.is_empty() {
                self.choose_subtitle(Some(0));
            }
        }
        for (_, l) in f.lines.into_iter().filter(|(n, _)| *n == now) {
            if l.is_empty() {
                self.say("These subtitles could not be read");
            }
            self.lines = l;
        }
        for (_, w) in f.words.into_iter().filter(|(n, _)| *n == now) {
            self.words = w;
        }
    }

    fn file_failed(&mut self, why: String) {
        let getting = self.news.lock().unwrap().getting.is_some() && ffmpeg::find().is_none();
        self.say(if getting { "This kind of file needs ffmpeg, which is being downloaded. Try again in a moment".into() } else { format!("{}: {why}", self.title) });
        self.failed += 1;
        let more = self.auto && self.failed < self.queue.items.len();
        match Some(()).filter(|_| more).and_then(|()| self.queue.next(true)) {
            Some(p) => self.start(p),
            None => self.close(),
        }
    }

    fn ended(&mut self) {
        self.over = true;
        self.remember();
        if self.sleep == Some(Sleep::AfterThis) {
            self.sleep = None;
        } else if self.auto || self.queue.repeat == crate::queue::Repeat::One {
            if let Some(p) = self.queue.next(false) {
                return self.start(p);
            }
        }
        self.wishes.push(Wish::State);
    }

    /// Nothing plays any more.
    pub fn close(&mut self) {
        self.remember();
        self.player.close();
        (self.current, self.watching) = (None, false);
        self.wishes.push(Wish::Title("Swoop Player".into()));
        self.wishes.push(Wish::State);
        self.leave_full();
    }

    pub fn leave_full(&mut self) {
        if self.full {
            self.wishes.push(Wish::Full(false));
        }
        if self.mini {
            self.wishes.push(Wish::Mini(false));
        }
    }

    pub fn told(&mut self, t: Told) {
        match t {
            Told::Play(on) if on != self.player.is_playing() => self.toggle(),
            Told::Skip(by) => self.skip(by),
            Told::Seek(to) => self.seek(to),
            _ => {}
        }
    }

    pub fn take_picture(&mut self, painter: &mut Painter) {
        let Some(folder) = dirs::picture_dir().map(|d| d.join("Swoop Player")).filter(|_| self.is_video()) else { return };
        let Ok(Some(i)) = painter.still(paint::MAIN, u32::MAX) else { return };
        let name = format!("{} {}.png", self.title, clock(self.player.position()).replace(':', "-"));
        let wake = self.wake.clone();
        self.say("Picture saved in Pictures, Swoop Player");
        std::thread::spawn(move || {
            let _ = std::fs::create_dir_all(&folder);
            let _ = i.save(folder.join(name));
            wake();
        });
    }

    /// True if a picture should be taken.
    pub fn keys(&mut self, ui: &Ui) -> bool {
        let ctx = ui.ctx();
        if ctx.input(|i| i.pointer.any_pressed()) {
            self.closing_menu = egui::Popup::is_any_open(ctx);
        }
        let ctrl = |k| ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, k));
        if ctrl(Key::O) {
            self.choose_files();
        }
        if ctrl(Key::F) {
            (self.watching, self.focus_search) = (false, true);
        }
        if ctx.egui_wants_keyboard_input() {
            return false;
        }
        let small = |k| ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, k));
        if small(Key::ArrowRight) {
            self.seek_by(60.0);
        }
        if small(Key::ArrowLeft) {
            self.seek_by(-60.0);
        }
        let shift = |k| ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, k));
        if shift(Key::ArrowRight) {
            self.seek_by(1.0);
        }
        if shift(Key::ArrowLeft) {
            self.seek_by(-1.0);
        }
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        // Menus close themselves with it.
        if !egui::Popup::is_any_open(ctx) && key(Key::Escape) {
            if self.full || self.mini {
                self.leave_full();
            } else if self.watching {
                self.watching = false;
            } else {
                self.group = None;
            }
        }
        if self.current.is_none() {
            return false;
        }
        if key(Key::Space) || key(Key::K) {
            self.toggle();
        }
        for (k, by) in [(Key::ArrowLeft, -5.0), (Key::ArrowRight, 5.0), (Key::J, -10.0), (Key::L, 10.0)] {
            if key(k) {
                self.seek_by(by);
            }
        }
        for (k, by) in [(Key::ArrowUp, 0.05), (Key::ArrowDown, -0.05)] {
            if key(k) {
                self.set_volume(self.settings.volume + by);
                self.say(format!("Volume {:.0} %", self.settings.volume * 100.0));
            }
        }
        for (k, n) in [Key::Num0, Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9].into_iter().zip(0..) {
            if key(k) {
                self.seek(self.player.info().duration * n as f64 / 10.0);
            }
        }
        if key(Key::M) {
            self.mute();
            self.say(if self.muted { "Muted" } else { "Sound on" });
        }
        if key(Key::N) {
            self.skip(1);
        }
        if key(Key::P) {
            self.skip(-1);
        }
        for (k, by) in [(Key::OpenBracket, -0.25), (Key::CloseBracket, 0.25)] {
            if key(k) {
                self.set_speed(self.speed + by);
            }
        }
        if key(Key::Backspace) {
            self.set_speed(1.0);
        }
        if key(Key::B) {
            self.mark_part();
        }
        if !self.is_video() || !self.watching {
            return false;
        }
        if key(Key::F) || key(Key::F11) || key(Key::Enter) {
            self.wishes.push(Wish::Full(!self.full));
        }
        if key(Key::I) {
            self.wishes.push(Wish::Mini(!self.mini));
        }
        for (k, by) in [(Key::Comma, -1), (Key::Period, 1)] {
            if key(k) {
                self.player.step(by);
                self.wishes.push(Wish::State);
            }
        }
        if key(Key::C) {
            self.next_subtitle();
        }
        for (k, by) in [(Key::G, -0.1), (Key::H, 0.1)] {
            if key(k) {
                self.set_delay(self.delay + by);
            }
        }
        if key(Key::A) {
            let i = self.player.info();
            if i.tracks.len() > 1 {
                self.choose_track((i.track + 1) % i.tracks.len());
            }
        }
        if key(Key::Z) {
            self.cycle_fit();
        }
        key(Key::S)
    }
}
