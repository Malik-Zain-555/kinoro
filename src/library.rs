//! The videos and songs in the user's folders. What was read once is kept, so that the next start has it at once.

use crate::{media::Frame, player, queue::natural, settings};
use lofty::{
    file::{AudioFile, TaggedFileExt},
    picture::PictureType,
    tag::{Accessor, ItemKey},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc, Mutex,
    },
    time::UNIX_EPOCH,
};
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub track: u32,
    pub duration: f64,
    pub is_song: bool,
    /// To see whether the file has changed, and which one is new.
    pub changed: u64,
    pub size: u64,
    /// What the search looks at.
    #[serde(skip)]
    pub words: String,
}

impl Item {
    pub fn fits(&self, wanted: &str) -> bool {
        wanted.split_whitespace().all(|w| self.words.contains(w))
    }
}

/// Small letters without accents.
pub fn fold(s: &str) -> String {
    s.nfd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).collect()
}

#[derive(Default)]
pub struct Library {
    items: Mutex<Arc<Vec<Item>>>,
    pub looking: AtomicBool,
    again: AtomicBool,
}

fn kept() -> Option<PathBuf> {
    Some(settings::Settings::path()?.with_file_name("library.json"))
}

impl Library {
    pub fn items(&self) -> Arc<Vec<Item>> {
        self.items.lock().unwrap().clone()
    }

    /// Look through the folders on another thread.
    pub fn scan(self: &Arc<Self>, folders: Vec<PathBuf>, wake: impl Fn() + Send + 'static) {
        if self.looking.swap(true, Relaxed) {
            self.again.store(true, Relaxed);
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            if me.items().is_empty() {
                let old: Vec<Item> = kept().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
                me.set(old);
                wake();
            }
            let old: HashMap<PathBuf, Item> = me.items().iter().map(|i| (i.path.clone(), i.clone())).collect();
            let mut files = vec![];
            for f in &folders {
                find(f, 0, &mut files);
            }
            files.sort();
            files.dedup();
            let same = files.len() == old.len() && files.iter().all(|(p, t, s)| old.get(p).is_some_and(|o| (o.changed, o.size) == (*t, *s)));
            if !same {
                let all = files.into_iter().map(|(p, t, s)| match old.get(&p) {
                    Some(o) if (o.changed, o.size) == (t, s) => o.clone(),
                    _ => read(p, t, s),
                });
                me.set(all.collect());
                if let (Some(p), Ok(b)) = (kept(), serde_json::to_vec(&*me.items())) {
                    settings::write(&p, &b);
                }
            }
            me.looking.store(false, Relaxed);
            wake();
        });
    }

    /// Whether the folders changed while they were being looked through.
    pub fn wants_again(&self) -> bool {
        !self.looking.load(Relaxed) && self.again.swap(false, Relaxed)
    }

    fn set(&self, mut all: Vec<Item>) {
        for i in &mut all {
            i.words = fold(&format!("{} {} {}", i.title, i.artist, i.album));
        }
        all.sort_by_cached_key(|i| fold(&i.title));
        *self.items.lock().unwrap() = Arc::new(all);
    }
}

fn find(folder: &Path, deep: u32, out: &mut Vec<(PathBuf, u64, u64)>) {
    if deep > 12 {
        return;
    }
    for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let (p, Ok(m)) = (e.path(), e.metadata()) else { continue };
        if m.is_dir() {
            find(&p, deep + 1, out);
        } else if player::is_media(&p) && m.len() > 0 {
            let changed = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            out.push((p, changed, m.len()));
        }
    }
}

pub fn title_of(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn read(path: PathBuf, changed: u64, size: u64) -> Item {
    let mut i = Item { title: title_of(&path), is_song: player::is_song(&path), changed, size, path, ..Default::default() };
    if !i.is_song {
        return i;
    }
    let Ok(f) = lofty::read_from_path(&i.path) else { return i };
    i.duration = f.properties().duration().as_secs_f64();
    if let Some(t) = f.primary_tag().or(f.first_tag()) {
        let clean = |s: Option<std::borrow::Cow<'_, str>>| s.map(|s| s.trim().to_string()).unwrap_or_default();
        i.title = Some(clean(t.title())).filter(|t| !t.is_empty()).unwrap_or(i.title);
        (i.artist, i.album, i.track) = (clean(t.artist()), clean(t.album()), t.track().unwrap_or(0));
    }
    i
}

/// Words of a song: in the file itself, or next to it.
pub fn words_of(song: &Path) -> String {
    for kind in ["lrc", "txt"] {
        if let Ok(b) = std::fs::read(song.with_extension(kind)) {
            return String::from_utf8_lossy(&b).into_owned();
        }
    }
    let Ok(f) = lofty::read_from_path(song) else { return String::new() };
    let found = f.tags().iter().find_map(|t| t.get_string(ItemKey::Lyrics).or_else(|| t.get_string(ItemKey::UnsyncLyrics)));
    found.unwrap_or_default().into()
}

/// The cover in a song, or the picture in its folder.
pub fn cover(song: &Path) -> Option<image::RgbaImage> {
    let inside = lofty::read_from_path(song).ok().and_then(|f| {
        let all: Vec<_> = f.tags().iter().flat_map(|t| t.pictures()).collect();
        let front = all.iter().find(|p| p.pic_type() == PictureType::CoverFront).or(all.first())?;
        image::load_from_memory(front.data()).ok()
    });
    let beside = || ["cover.jpg", "folder.jpg", "cover.png", "front.jpg"].iter().find_map(|n| image::open(song.with_file_name(n)).ok());
    Some(inside.or_else(beside)?.thumbnail(512, 512).into_rgba8())
}

/// The files to play when one of them is opened alone: the others of its kind in the same folder.
pub fn neighbours(p: &Path) -> Vec<PathBuf> {
    let song = player::is_song(p);
    let files = p.parent().and_then(|d| std::fs::read_dir(d).ok());
    let all = files.into_iter().flatten().flatten().map(|f| f.path());
    let mut all: Vec<PathBuf> = all.filter(|f| player::is_media(f) && player::is_song(f) == song).collect();
    if !all.iter().any(|f| f == p) {
        all.push(p.into());
    }
    all.sort_by(|a, b| natural(a, b));
    all
}

/// Everything in what was dropped or given on the command line.
pub fn gather(given: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = vec![];
    for g in given {
        if g.is_dir() {
            let mut files = vec![];
            find(g, 0, &mut files);
            let mut files: Vec<PathBuf> = files.into_iter().map(|f| f.0).collect();
            files.sort_by(|a, b| (a.parent(), ()).cmp(&(b.parent(), ())).then_with(|| natural(a, b)));
            out.extend(files);
        } else if g.is_file() {
            out.push(g.clone());
        }
    }
    out
}

/// What a file looks like in a list.
pub enum Pic {
    Image(image::RgbaImage),
    Frame(Box<Frame>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_ignores_case_and_accents() {
        let words = fold("Déjà Vu Beyoncé B'Day");
        let i = Item { words, ..Default::default() };
        assert!(i.fits(&fold("beyonce deja")) && i.fits(&fold("DAY")) && i.fits(""));
        assert!(!i.fits("jay"));
    }

    #[test]
    fn folders_are_gathered_in_order() {
        let d = std::env::temp_dir().join("swoop-player-gather");
        std::fs::create_dir_all(d.join("two")).unwrap();
        for f in ["10.mp3", "9.mp3", "note.txt", "two/1.mp4"] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        let names = |v: Vec<PathBuf>| v.iter().map(|p| title_of(p)).collect::<Vec<_>>();
        assert_eq!(names(gather(std::slice::from_ref(&d))), ["9", "10", "1"]);
        assert_eq!(names(neighbours(&d.join("10.mp3"))), ["9", "10"]);
        std::fs::remove_dir_all(d).unwrap();
    }
}
