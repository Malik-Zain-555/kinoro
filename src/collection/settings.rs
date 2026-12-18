//! Settings, playlists and where the user stopped, kept as JSON next to Swoop's own settings.

use crate::{dsp::Tone, queue::Repeat};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Playlist {
    pub name: String,
    pub items: Vec<PathBuf>,
}

/// A video that was not watched to the end.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stopped {
    pub path: PathBuf,
    pub at: f64,
    pub of: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Where videos and songs are looked for.
    pub folders: Vec<PathBuf>,
    /// 0 to 2. Above 1 is louder than the file.
    pub volume: f32,
    pub tone: Tone,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub subtitles: bool,
    pub subtitle_size: f32,
    pub playlists: Vec<Playlist>,
    /// The latest one last.
    pub stopped: Vec<Stopped>,
    pub size: (u32, u32),
    /// The user does not want to be asked to install.
    pub no_install: bool,
    /// Whether what makes subtitles is wanted. None before the question, which comes while installing.
    pub speech: Option<bool>,
    /// Take part in the anonymous count of users.
    pub be_counted: bool,
    pub count_notice_seen: bool,
    /// Days since 1970.
    pub last_counted: Option<i64>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            folders: usual_folders(),
            volume: 1.0,
            tone: Tone::default(),
            shuffle: false,
            repeat: Repeat::Off,
            subtitles: true,
            subtitle_size: 1.0,
            playlists: vec![],
            stopped: vec![],
            size: (1100, 700),
            no_install: false,
            speech: None,
            be_counted: true,
            count_notice_seen: false,
            last_counted: None,
        }
    }
}

/// Music, Videos, and where Swoop puts its downloads.
fn usual_folders() -> Vec<PathBuf> {
    let swoop = dirs::config_dir().and_then(|d| std::fs::read(d.join("Swoop").join("settings.json")).ok());
    let swoop = swoop.and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    let downloads = swoop.and_then(|s| Some(PathBuf::from(s.get("folder")?.as_str()?))).or_else(dirs::download_dir);
    let mut all: Vec<PathBuf> = [dirs::audio_dir(), dirs::video_dir(), downloads].into_iter().flatten().collect();
    all.sort();
    all.dedup();
    all
}

/// With less than this left, a video counts as watched.
const CREDITS: f64 = 0.95;
const MOST: usize = 200;

impl Settings {
    /// KINORO_SETTINGS names another file, for a portable copy or for testing.
    pub fn path() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("KINORO_SETTINGS") {
            return Some(p.into());
        }
        Some(dirs::config_dir()?.join("Kinoro").join("settings.json"))
    }

    pub fn is_separate() -> bool {
        std::env::var_os("KINORO_SETTINGS").is_some()
    }

    /// Until 0.1.0 Kinoro was called Swoop Player. Playlists and places come along.
    fn bring_old() {
        let Some(new) = Self::path().filter(|p| !Self::is_separate() && !p.exists()) else { return };
        let Some(old) = dirs::config_dir().map(|d| d.join("Swoop Player")) else { return };
        bring(&old, &new);
    }

    pub fn load() -> Self {
        Self::bring_old();
        Self::path().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(p) = Self::path() else { return };
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            write(&p, &b);
        }
    }

    pub fn remember(&mut self, path: &Path, at: f64, of: f64) {
        self.stopped.retain(|s| s.path != path);
        if at > 5.0 && of > 60.0 && at < of * CREDITS {
            self.stopped.push(Stopped { path: path.into(), at, of });
            let extra = self.stopped.len().saturating_sub(MOST);
            self.stopped.drain(..extra);
        }
    }

    /// Makes the playlist if there is none of that name. What is in it already is not added again.
    pub fn add_to_playlist(&mut self, name: &str, items: &[PathBuf]) {
        let at = match self.playlists.iter().position(|l| l.name == name) {
            Some(at) => at,
            None => {
                self.playlists.push(Playlist { name: name.into(), items: vec![] });
                self.playlists.len() - 1
            }
        };
        let l = &mut self.playlists[at].items;
        for p in items {
            if !l.contains(p) {
                l.push(p.clone());
            }
        }
    }

    pub fn move_in_playlist(&mut self, name: &str, from: usize, to: usize) {
        let Some(l) = self.playlists.iter_mut().find(|l| l.name == name) else { return };
        if from < l.items.len() && to < l.items.len() {
            let p = l.items.remove(from);
            l.items.insert(to, p);
        }
    }

    pub fn stopped_at(&self, path: &Path) -> f64 {
        self.stopped.iter().find(|s| s.path == path).map_or(0.0, |s| s.at)
    }
}

/// Written next to it first, so that a crash cannot leave half a file.
/// Copy the settings and the library from the old folder next to `new`.
fn bring(old: &Path, new: &Path) {
    let Some(folder) = new.parent().filter(|_| old.join("settings.json").is_file()) else { return };
    let _ = std::fs::create_dir_all(folder);
    // The settings last, because they say that it is done.
    let _ = std::fs::copy(old.join("library.json"), folder.join("library.json"));
    let _ = std::fs::copy(old.join("settings.json"), new);
}

pub fn write(p: &Path, bytes: &[u8]) {
    let part = p.with_extension("part");
    let _ = p.parent().map(std::fs::create_dir_all);
    if std::fs::write(&part, bytes).is_ok() {
        let _ = std::fs::rename(&part, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(s: &Settings) -> Vec<&str> {
        s.playlists[0].items.iter().map(|p| p.to_str().unwrap()).collect()
    }

    #[test]
    fn playlist_items_move() {
        let mut s = Settings::default();
        s.add_to_playlist("L", &["a".into(), "b".into(), "c".into()]);
        s.move_in_playlist("L", 0, 2);
        assert_eq!(list(&s), ["b", "c", "a"]);
        s.move_in_playlist("L", 2, 1);
        assert_eq!(list(&s), ["b", "a", "c"]);
        s.move_in_playlist("L", 5, 0);
        s.move_in_playlist("other", 0, 1);
        assert_eq!(list(&s), ["b", "a", "c"]);
    }

    #[test]
    fn adding_skips_what_is_there() {
        let mut s = Settings::default();
        s.add_to_playlist("L", &["a".into(), "b".into()]);
        s.add_to_playlist("L", &["b".into(), "c".into(), "c".into()]);
        assert_eq!(list(&s), ["a", "b", "c"]);
        assert_eq!(s.playlists.len(), 1);
    }

    #[test]
    fn a_video_goes_on_where_it_stopped_unless_it_was_over() {
        let mut s = Settings::default();
        let p = Path::new("a.mp4");
        s.remember(p, 100.0, 600.0);
        assert_eq!(s.stopped_at(p), 100.0);
        s.remember(p, 590.0, 600.0);
        assert_eq!((s.stopped_at(p), s.stopped.len()), (0.0, 0));
        s.remember(p, 20.0, 30.0); // too short to matter
        assert_eq!(s.stopped_at(p), 0.0);
    }

    #[test]
    fn settings_of_the_old_name_come_along() {
        let d = std::env::temp_dir().join(format!("kinoro-old-{}", std::process::id()));
        let (old, new) = (d.join("old"), d.join("new").join("settings.json"));
        std::fs::create_dir_all(&old).unwrap();
        bring(&old, &new);
        assert!(!new.exists());
        std::fs::write(old.join("settings.json"), "1").unwrap();
        std::fs::write(old.join("library.json"), "2").unwrap();
        bring(&old, &new);
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "1");
        assert_eq!(std::fs::read_to_string(new.with_file_name("library.json")).unwrap(), "2");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn old_settings_files_keep_working() {
        let s: Settings = serde_json::from_str(r#"{"volume": 0.5, "something": 1}"#).unwrap();
        assert_eq!((s.volume, s.subtitles), (0.5, true));
    }
}
