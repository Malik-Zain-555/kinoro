//! Pictures made on the side: covers and first looks for the lists, and the small picture above the time line.

use crate::{
    gpu::Gpu,
    library::{cover, Pic},
    media::{self, Frame, Video},
    player::is_song,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

type Wake = Arc<dyn Fn() + Send + Sync>;

/// Covers and first looks, one after the other. The one asked for last comes first, because it is on screen.
pub struct Pics {
    s: Arc<(Mutex<Work>, Condvar)>,
}

#[derive(Default)]
struct Work {
    wanted: Vec<PathBuf>,
    done: Vec<(PathBuf, Option<Pic>)>,
}

impl Pics {
    pub fn new(gpu: Gpu, wake: Wake) -> Pics {
        let s: Arc<(Mutex<Work>, Condvar)> = Arc::default();
        // Songs are quick, and should not wait for videos.
        for songs in [true, false] {
            let (s, gpu, wake) = (s.clone(), gpu.clone(), wake.clone());
            std::thread::spawn(move || {
                media::start();
                loop {
                    let path = {
                        let mut w = s.0.lock().unwrap();
                        loop {
                            if let Some(i) = w.wanted.iter().rposition(|p| is_song(p) == songs) {
                                break w.wanted.remove(i);
                            }
                            w = s.1.wait(w).unwrap();
                        }
                    };
                    let pic = if songs { cover(&path).map(Pic::Image) } else { first_look(&path, &gpu).map(|f| Pic::Frame(Box::new(f))) };
                    s.0.lock().unwrap().done.push((path, pic));
                    wake();
                }
            });
        }
        Pics { s }
    }

    pub fn ask(&self, p: &Path) {
        let mut w = self.s.0.lock().unwrap();
        w.wanted.push(p.into());
        // What has been scrolled past is asked for again when it comes back.
        let extra = w.wanted.len().saturating_sub(60);
        let forgotten: Vec<PathBuf> = w.wanted.drain(..extra).collect();
        w.done.extend(forgotten.into_iter().map(|p| (p, None)));
        self.s.1.notify_all();
    }

    pub fn take(&self) -> Vec<(PathBuf, Option<Pic>)> {
        std::mem::take(&mut self.s.0.lock().unwrap().done)
    }
}

/// Not from the very start, which is often black.
fn first_look(p: &Path, gpu: &Gpu) -> Option<Frame> {
    let mut v = Video::open(p, gpu).ok()??;
    if v.duration > 3.0 {
        v.seek(v.duration * 0.1).ok()?;
        v.rough = true;
    }
    v.next(|| false).ok()?
}

/// Follows the pointer on the time line with a reader of its own.
pub struct Preview {
    s: Arc<(Mutex<Peek>, Condvar)>,
}

#[derive(Default)]
struct Peek {
    wanted: Option<(PathBuf, f64)>,
    frame: Option<Frame>,
}

impl Preview {
    pub fn new(gpu: Gpu, wake: Wake) -> Preview {
        let s: Arc<(Mutex<Peek>, Condvar)> = Arc::default();
        let t = s.clone();
        std::thread::spawn(move || {
            media::start();
            let mut open: Option<(PathBuf, Video)> = None;
            loop {
                let (path, at) = {
                    let mut p = t.0.lock().unwrap();
                    loop {
                        if let Some(w) = p.wanted.take() {
                            break w;
                        }
                        let (q, over) = t.1.wait_timeout(p, Duration::from_secs(if open.is_some() { 8 } else { 3600 })).unwrap();
                        p = q;
                        // A second decoder takes a lot of memory.
                        if over.timed_out() {
                            open = None;
                        }
                    }
                };
                if open.as_ref().is_none_or(|o| o.0 != path) {
                    open = Video::open(&path, &gpu).ok().flatten().map(|v| (path, v));
                }
                let Some((_, v)) = &mut open else { continue };
                // First the nearest picture that stands alone, which is there at once. Then the right one.
                for rough in [true, false] {
                    let newer = || t.0.lock().unwrap().wanted.is_some();
                    if v.seek(at).is_err() || newer() {
                        break;
                    }
                    v.rough = rough;
                    let Ok(Some(f)) = v.next(newer) else { break };
                    t.0.lock().unwrap().frame = Some(f);
                    wake();
                }
            }
        });
        Preview { s }
    }

    pub fn ask(&self, p: &Path, at: f64) {
        self.s.0.lock().unwrap().wanted = Some((p.into(), at));
        self.s.1.notify_all();
    }

    pub fn take(&self) -> Option<Frame> {
        self.s.0.lock().unwrap().frame.take()
    }
}
