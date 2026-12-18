//! Which parts of the sound are done. The work follows the viewer, so they are not done in order.

#[derive(Default)]
pub struct Done(Vec<(f64, f64)>);

/// Parts shorter than this are nothing.
const SMALL: f64 = 0.05;

impl Done {
    pub fn add(&mut self, from: f64, to: f64) {
        self.0.push((from, to));
        self.0.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut all: Vec<(f64, f64)> = vec![];
        for (a, b) in self.0.drain(..) {
            match all.last_mut() {
                Some(l) if a <= l.1 + SMALL => l.1 = l.1.max(b),
                _ => all.push((a, b)),
            }
        }
        self.0 = all;
    }

    /// Like "0.000-12.500,30.000-40.000". What cannot be read is left out.
    pub fn parse(text: &str) -> Done {
        let mut d = Done::default();
        for (a, b) in text.split(',').filter_map(|p| p.split_once('-')) {
            if let (Ok(a), Ok(b)) = (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
                if a.is_finite() && b.is_finite() && b > a {
                    d.add(a, b);
                }
            }
        }
        d
    }

    /// The player writes the same text itself.
    #[cfg(test)]
    pub fn format(&self) -> String {
        self.0.iter().map(|(a, b)| format!("{a:.3}-{b:.3}")).collect::<Vec<_>>().join(",")
    }

    pub fn seconds(&self) -> f64 {
        self.0.iter().map(|(a, b)| b - a).sum()
    }

    /// The next part to do for someone who is at `at`: what comes from there on, then what was left out before.
    /// With where the viewer is in it.
    pub fn next(&self, at: f64, length: f64) -> Option<(f64, f64, f64)> {
        let mut open = vec![];
        let mut from = 0.0;
        for (a, b) in self.0.iter().copied().chain([(length, length)]) {
            if a - from > SMALL {
                open.push((from, a));
            }
            from = b.max(from);
        }
        let at = at.clamp(0.0, length);
        let ahead = open.iter().find(|(_, b)| *b > at + SMALL).map(|(a, b)| (*a, *b, at.max(*a)));
        ahead.or_else(|| open.first().map(|(a, b)| (*a, *b, *a)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_goes_on_from_the_viewer_and_then_fills_what_is_left() {
        let mut d = Done::default();
        assert_eq!(d.next(50.0, 100.0), Some((0.0, 100.0, 50.0)));
        d.add(50.0, 70.0);
        assert_eq!(d.next(50.0, 100.0), Some((70.0, 100.0, 70.0)));
        assert_eq!(d.next(10.0, 100.0), Some((0.0, 50.0, 10.0)));
        d.add(70.0, 100.0);
        assert_eq!(d.seconds(), 50.0);
        assert_eq!(d.next(90.0, 100.0), Some((0.0, 50.0, 0.0)));
        d.add(0.0, 50.0);
        assert_eq!(d.next(20.0, 100.0), None);
        assert_eq!(Done::default().next(0.0, 0.0), None);
    }

    #[test]
    fn done_parts_are_given_on_as_text() {
        let text = "0.000-12.500,30.000-40.000";
        assert_eq!(Done::parse(text).format(), text);
        assert_eq!(Done::parse("").seconds(), 0.0);
        assert_eq!(Done::parse("x-1,2.000-3.000").format(), "2.000-3.000");
    }
}
