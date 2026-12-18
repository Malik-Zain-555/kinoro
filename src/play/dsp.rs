//! What happens to the sound on its way out: speed without changing the pitch, equalizer, even volume.
//! Samples are pairs of left and right at 48 kHz.

use crate::media::RATE;
use serde::{Deserialize, Serialize};

/// Changes the speed by repeating or leaving out short pieces, cut where the waves fit together (WSOLA).
#[derive(Default)]
pub struct Tempo {
    input: Vec<f32>,
    /// Where the next piece is due in `input`, in pairs.
    due: f64,
    /// How the last piece would have gone on.
    tail: Vec<f32>,
}

/// New sound with each step, 20 ms.
const STEP: usize = 960;
const OVERLAP: usize = 480;
/// How far a piece may be moved to fit.
const SEARCH: usize = 480;

impl Tempo {
    pub fn clear(&mut self) {
        *self = Tempo::default();
    }

    pub fn process(&mut self, samples: &[f32], speed: f64, out: &mut Vec<f32>) {
        self.input.extend_from_slice(samples);
        loop {
            let first = self.due as usize;
            if (first + 2 * SEARCH + STEP + OVERLAP) * 2 > self.input.len() {
                break;
            }
            let at = first + if self.tail.is_empty() { 0 } else { self.best(first) };
            let piece = &self.input[at * 2..(at + STEP + OVERLAP) * 2];
            for i in 0..STEP {
                let in_ = if i < OVERLAP && !self.tail.is_empty() { i as f32 / OVERLAP as f32 } else { 1.0 };
                for side in 0..2 {
                    let k = i * 2 + side;
                    let old = if in_ < 1.0 { self.tail[k] * (1.0 - in_) } else { 0.0 };
                    out.push(piece[k] * in_ + old);
                }
            }
            self.tail = piece[STEP * 2..].to_vec();
            self.due += STEP as f64 * speed;
            let gone = (self.due as usize).min(self.input.len() / 2);
            if gone > RATE as usize {
                self.input.drain(..gone * 2);
                self.due -= gone as f64;
            }
        }
    }

    /// The shift at which the input looks most like the tail.
    fn best(&self, first: usize) -> usize {
        // Every fourth sample of both sides together is enough to find the fit.
        let mono = |v: &[f32], i: usize| v[i * 2] + v[i * 2 + 1];
        let score = |shift: usize| {
            let (mut like, mut power) = (0.0f32, 1e-9f32);
            for i in (0..OVERLAP).step_by(4) {
                let b = mono(&self.input, first + shift + i);
                like += mono(&self.tail, i) * b;
                power += b * b;
            }
            like / power.sqrt()
        };
        let highest = |shifts: &mut dyn Iterator<Item = usize>| {
            shifts.map(|s| (s, score(s))).max_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |b| b.0)
        };
        let rough = highest(&mut (0..2 * SEARCH).step_by(6));
        highest(&mut (rough.saturating_sub(5)..(rough + 6).min(2 * SEARCH)))
    }
}

pub const BANDS: [f32; 10] = [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];

pub const PRESETS: [(&str, [f32; 10]); 7] = [
    ("Flat", [0.0; 10]),
    ("Bass", [7.0, 6.0, 5.0, 3.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Treble", [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 4.0, 5.0, 6.0]),
    ("Voice", [-4.0, -3.0, -1.0, 1.0, 3.0, 4.0, 4.0, 3.0, 1.0, 0.0]),
    ("Rock", [5.0, 4.0, 2.0, 0.0, -1.0, -1.0, 1.0, 3.0, 4.0, 4.0]),
    ("Electronic", [5.0, 5.0, 2.0, 0.0, -2.0, 1.0, 0.0, 2.0, 4.0, 5.0]),
    ("Quiet night", [-6.0, -5.0, -3.0, 0.0, 2.0, 3.0, 2.0, 1.0, -1.0, -3.0]),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tone {
    pub on: bool,
    /// Decibels for each of `BANDS`.
    pub bands: [f32; 10],
    pub even: bool,
}

impl Default for Tone {
    fn default() -> Self {
        Tone { on: false, bands: [0.0; 10], even: false }
    }
}

#[derive(Clone, Copy, Default)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    memory: [[f32; 2]; 2],
}

impl Biquad {
    /// Raises or lowers what is around `hz` (Audio EQ Cookbook, peaking).
    fn set(&mut self, hz: f32, db: f32) {
        let amp = 10f32.powf(db / 40.0);
        let w = std::f32::consts::TAU * hz / RATE as f32;
        let alpha = w.sin() / (2.0 * 1.41);
        let a0 = 1.0 + alpha / amp;
        self.b = [(1.0 + alpha * amp) / a0, -2.0 * w.cos() / a0, (1.0 - alpha * amp) / a0];
        self.a = [-2.0 * w.cos() / a0, (1.0 - alpha / amp) / a0];
    }

    fn run(&mut self, side: usize, x: f32) -> f32 {
        let m = &mut self.memory[side];
        let y = self.b[0] * x + m[0];
        m[0] = self.b[1] * x - self.a[0] * y + m[1];
        m[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// Equalizer, even volume, and a limit so that neither can crackle.
pub struct Shape {
    tone: Tone,
    filters: [Biquad; 10],
    /// Louder than the file, for quiet ones. 1 leaves it.
    boost: f32,
    /// Mean power of the last seconds, and how much the volume is being changed for it.
    power: f32,
    gain: f32,
    limit: f32,
}

/// What even volume aims for, a common level for music.
const TARGET: f32 = 0.16;

impl Shape {
    pub fn new() -> Self {
        Shape { tone: Tone::default(), filters: Default::default(), boost: 1.0, power: 0.0, gain: 1.0, limit: 1.0 }
    }

    pub fn set(&mut self, tone: &Tone, boost: f32) {
        self.boost = boost;
        if *tone != self.tone {
            self.tone = tone.clone();
            for (f, (hz, db)) in self.filters.iter_mut().zip(BANDS.into_iter().zip(tone.bands)) {
                f.set(hz, db);
            }
        }
    }

    /// Another file starts.
    pub fn forget_volume(&mut self) {
        (self.power, self.gain) = (0.0, 1.0);
    }

    pub fn process(&mut self, samples: &mut [f32]) {
        let bands: Vec<usize> = if self.tone.on { (0..10).filter(|i| self.tone.bands[*i] != 0.0).collect() } else { vec![] };
        if bands.is_empty() && !self.tone.even && self.boost == 1.0 && self.limit >= 1.0 {
            return;
        }
        for pair in samples.chunks_exact_mut(2) {
            for (side, s) in pair.iter_mut().enumerate() {
                for i in &bands {
                    *s = self.filters[*i].run(side, *s);
                }
            }
            if self.tone.even {
                let now = (pair[0] * pair[0] + pair[1] * pair[1]) / 2.0;
                // Silence says nothing about how loud the music is.
                if now > 1e-6 {
                    self.power += (now - self.power) * if self.power == 0.0 { 1.0 } else { 1.0 / (RATE as f32 * 2.0) };
                }
                let wanted = (TARGET / self.power.sqrt().max(1e-4)).clamp(0.25, 4.0);
                self.gain += (wanted - self.gain) / (RATE as f32 * 0.8);
            } else {
                self.gain = 1.0;
            }
            let all = self.gain * self.boost;
            let top = pair[0].abs().max(pair[1].abs()) * all;
            // Down at once, up again slowly.
            let room = if top > 0.98 { 0.98 / top } else { 1.0 };
            self.limit = room.min(self.limit + (1.0 - self.limit) * 0.0002 + 1e-7);
            for s in pair {
                *s *= all * self.limit;
            }
        }
    }
}

/// Without the silence that MP3 and AAC add at both ends, which would be a gap between songs that belong together.
pub fn trim_start(samples: &mut Vec<f32>) {
    let silent = samples.iter().position(|s| s.abs() > 0.0005).unwrap_or(samples.len()) / 2 * 2;
    samples.drain(..silent);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, seconds: f32) -> Vec<f32> {
        let one = |i: usize| (std::f32::consts::TAU * hz * i as f32 / RATE as f32).sin() * 0.3;
        (0..(RATE as f32 * seconds) as usize).flat_map(|i| [one(i); 2]).collect()
    }

    fn pitch(s: &[f32]) -> f32 {
        let left: Vec<f32> = s.iter().step_by(2).copied().collect();
        let rises = left.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        rises as f32 * RATE as f32 / left.len() as f32
    }

    fn strength(s: &[f32]) -> f32 {
        let end = &s[s.len() / 2..];
        (end.iter().map(|x| x * x).sum::<f32>() / end.len() as f32).sqrt()
    }

    #[test]
    fn speed_changes_the_length_and_not_the_pitch() {
        for speed in [0.25, 0.5, 1.25, 2.0, 4.0] {
            let (mut t, mut out) = (Tempo::default(), vec![]);
            for part in tone(440.0, 4.0).chunks(2048) {
                t.process(part, speed, &mut out);
            }
            let length = out.len() as f64 / 2.0 / RATE as f64;
            assert!((length - 4.0 / speed).abs() < 0.15 / speed.min(1.0), "{speed}: {length}");
            assert!((pitch(&out) - 440.0).abs() < 4.0, "{speed}: {}", pitch(&out));
            assert!((strength(&out) - strength(&tone(440.0, 1.0))).abs() < 0.02, "{speed}");
        }
    }

    #[test]
    fn the_equalizer_changes_only_what_it_should() {
        let run = |tone_: Tone, hz| {
            let mut s = tone(hz, 1.0);
            let mut e = Shape::new();
            e.set(&tone_, 1.0);
            e.process(&mut s);
            strength(&s) / strength(&tone(hz, 1.0))
        };
        let mut t = Tone { on: true, ..Default::default() };
        assert_eq!(run(t.clone(), 1000.0), 1.0);
        t.bands[5] = 6.0;
        assert!((run(t.clone(), 1000.0) - 2.0).abs() < 0.05);
        assert!((run(t.clone(), 60.0) - 1.0).abs() < 0.05);
        t.on = false;
        assert_eq!(run(t, 1000.0), 1.0);
    }

    #[test]
    fn even_volume_brings_quiet_and_loud_together_without_crackling() {
        let run = |by: f32, boost: f32| {
            let mut s: Vec<f32> = tone(440.0, 10.0).iter().map(|s| s * by).collect();
            let mut e = Shape::new();
            e.set(&Tone { even: true, ..Default::default() }, boost);
            e.process(&mut s);
            assert!(s.iter().all(|s| s.abs() <= 0.99));
            strength(&s)
        };
        assert!((run(0.3, 1.0) / run(3.0, 1.0) - 1.0).abs() < 0.1);
        run(3.0, 3.0);
    }

    #[test]
    fn silence_at_the_start_goes() {
        let mut s = vec![0.0, 0.0, 0.0001, 0.0, 0.0, 0.2, 0.1, 0.1];
        trim_start(&mut s);
        assert_eq!(s, [0.0, 0.2, 0.1, 0.1]);
    }
}
