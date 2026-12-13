//! What plays after what.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Default)]
pub struct Queue {
    pub items: Vec<PathBuf>,
    /// Positions in `items`, in the order they play.
    order: Vec<usize>,
    /// Position in `order`.
    now: usize,
    shuffle: bool,
    pub repeat: Repeat,
    seed: u64,
}

impl Queue {
    pub fn new(shuffle: bool, repeat: Repeat) -> Self {
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1;
        Queue { shuffle, repeat, seed, ..Default::default() }
    }

    pub fn set(&mut self, items: Vec<PathBuf>, first: usize) {
        self.items = items;
        self.now = first.min(self.items.len().saturating_sub(1));
        self.order = (0..self.items.len()).collect();
        if self.shuffle {
            self.mix();
        }
    }

    /// Random numbers good enough for music (xorshift).
    fn random(&mut self, below: usize) -> usize {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed % below.max(1) as u64) as usize
    }

    /// The current one first, the others in any order.
    fn mix(&mut self) {
        if self.order.is_empty() {
            return;
        }
        self.order.swap(0, self.now);
        for i in (2..self.order.len()).rev() {
            let k = 1 + self.random(i);
            self.order.swap(i, k);
        }
        self.now = 0;
    }

    pub fn is_shuffled(&self) -> bool {
        self.shuffle
    }

    pub fn set_shuffle(&mut self, on: bool) {
        if on == self.shuffle {
            return;
        }
        self.shuffle = on;
        if on {
            self.mix();
        } else if let Some(i) = self.position() {
            self.order = (0..self.items.len()).collect();
            self.now = i;
        }
    }

    /// The place of the current one in `items`.
    pub fn position(&self) -> Option<usize> {
        self.order.get(self.now).copied()
    }

    pub fn current(&self) -> Option<&Path> {
        self.items.get(self.position()?).map(PathBuf::as_path)
    }

    /// Position in `order` of what comes next. `asked` is when the user wants it, who does not want the same again.
    fn after(&self, asked: bool) -> Option<usize> {
        match self.repeat {
            Repeat::One if !asked => Some(self.now),
            _ if self.now + 1 < self.order.len() => Some(self.now + 1),
            Repeat::Off => None,
            _ => Some(0).filter(|_| !self.order.is_empty()),
        }
    }

    pub fn peek(&self) -> Option<&Path> {
        self.items.get(*self.order.get(self.after(false)?)?).map(PathBuf::as_path)
    }

    pub fn next(&mut self, asked: bool) -> Option<PathBuf> {
        self.now = self.after(asked)?;
        self.current().map(Into::into)
    }

    pub fn previous(&mut self) -> Option<PathBuf> {
        self.now = match self.now {
            0 if self.repeat != Repeat::Off => self.order.len().checked_sub(1)?,
            n => n.checked_sub(1)?,
        };
        self.current().map(Into::into)
    }

    /// Go to one by its place in `items`.
    pub fn jump(&mut self, item: usize) -> Option<PathBuf> {
        self.now = self.order.iter().position(|i| *i == item)?;
        self.current().map(Into::into)
    }

    /// Put some at the end, or right after the current one.
    pub fn add(&mut self, items: Vec<PathBuf>, soon: bool) {
        let first = self.items.len();
        let new = first..first + items.len();
        self.items.extend(items);
        let at = if soon && !self.order.is_empty() { self.now + 1 } else { self.order.len() };
        self.order.splice(at..at, new);
        // What is seen should be what is played.
        if !self.shuffle {
            self.items = self.order.iter().map(|i| self.items[*i].clone()).collect();
            self.order = (0..self.items.len()).collect();
        }
    }

    /// Take one out by its place in `items`. The current one stays.
    pub fn remove(&mut self, item: usize) {
        if self.position() == Some(item) || item >= self.items.len() {
            return;
        }
        self.items.remove(item);
        let at = self.order.iter().position(|i| *i == item).expect("each item has a place");
        self.order.remove(at);
        self.order.iter_mut().filter(|i| **i > item).for_each(|i| *i -= 1);
        if at < self.now {
            self.now -= 1;
        }
    }
}

/// "Part 2" before "Part 10", and no difference between large and small letters.
pub fn natural(a: &Path, b: &Path) -> std::cmp::Ordering {
    let key = |p: &Path| {
        let name = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let mut parts: Vec<(u64, String)> = vec![];
        let (mut digits, mut text) = (String::new(), String::new());
        for c in name.chars().chain(['\0']) {
            if c.is_ascii_digit() {
                digits.push(c);
                continue;
            }
            if !digits.is_empty() {
                parts.push((0, std::mem::take(&mut text)));
                parts.push((digits.parse().unwrap_or(u64::MAX), String::new()));
                digits.clear();
            }
            text.push(c);
        }
        parts.push((0, text));
        parts
    };
    key(a).cmp(&key(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn five(shuffle: bool, repeat: Repeat, first: usize) -> Queue {
        let mut q = Queue::new(shuffle, repeat);
        q.set((0..5).map(|i| format!("{i}").into()).collect(), first);
        q
    }
    fn name(p: Option<PathBuf>) -> String {
        p.map(|p| p.display().to_string()).unwrap_or_default()
    }

    #[test]
    fn shuffle_plays_everything_once_and_starts_with_the_current_one() {
        for _ in 0..20 {
            let mut q = five(true, Repeat::Off, 3);
            let mut all = vec![name(q.current().map(Into::into))];
            assert_eq!(all[0], "3");
            while let Some(p) = q.next(false) {
                all.push(name(Some(p)));
            }
            all.sort();
            assert_eq!(all, ["0", "1", "2", "3", "4"]);
        }
        let mut q = five(true, Repeat::Off, 3);
        q.set_shuffle(false);
        assert_eq!(name(q.next(true)), "4");
    }

    #[test]
    fn repeat() {
        let mut q = five(false, Repeat::Off, 4);
        assert_eq!(q.peek(), None);
        assert_eq!(q.next(true), None);
        q.repeat = Repeat::One;
        assert_eq!(name(q.next(false)), "4");
        assert_eq!(name(q.next(true)), "0");
        assert_eq!(name(q.previous()), "4");
        q.repeat = Repeat::All;
        assert_eq!(name(q.next(false)), "0");
        let mut empty = Queue::new(true, Repeat::All);
        assert_eq!((empty.next(true), empty.previous()), (None, None));
    }

    #[test]
    fn adding_and_removing_keeps_the_current_one() {
        let mut q = five(false, Repeat::Off, 2);
        q.add(vec!["soon".into()], true);
        q.add(vec!["last".into()], false);
        assert_eq!(q.items[3].to_str(), Some("soon"));
        q.remove(0);
        q.remove(1); // the current one
        assert_eq!(name(q.current().map(Into::into)), "2");
        assert_eq!(name(q.next(true)), "soon");
        let mut q = five(true, Repeat::Off, 2);
        q.add(vec!["soon".into()], true);
        q.remove(0);
        assert_eq!(name(q.next(true)), "soon");
    }

    #[test]
    fn numbers_are_sorted_as_numbers() {
        let mut v: Vec<PathBuf> = ["b", "Part 10", "part 2", "Part 1 b", "10 a", "9 a"].map(Into::into).into();
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v.iter().map(|p| p.to_str().unwrap()).collect::<Vec<_>>(), ["9 a", "10 a", "b", "Part 1 b", "part 2", "Part 10"]);
    }
}
