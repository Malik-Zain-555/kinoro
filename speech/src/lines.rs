//! Words with times become lines a person can read: whole sentences if they fit, at most two rows, cut at pauses and commas.

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub from: f64,
    pub to: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub from: f64,
    pub to: f64,
    /// One or two rows.
    pub text: String,
}

/// Letters in a row.
const ROW: usize = 42;
/// Seconds a line may stay.
const LONGEST: f64 = 7.0;
/// Shorter ones cannot be read.
const SHORTEST: f64 = 1.0;
/// Silence that ends a line.
const PAUSE: f64 = 0.8;
/// A line stays a little longer than the voice.
const LINGER: f64 = 0.6;
/// Between two lines, so that the eye sees the change.
const GAP: f64 = 0.08;

/// A line does not end well with these.
const HANGING: [&str; 22] = [
    "a", "an", "the", "this", "that", "of", "to", "in", "on", "at", "for", "with", "and", "or", "but", "my", "your", "his", "her", "our",
    "their", "is",
];

fn length(w: &[Word]) -> usize {
    w.iter().map(|w| w.text.chars().count() + 1).sum::<usize>().saturating_sub(1)
}

fn lasts(w: &[Word]) -> f64 {
    w[w.len() - 1].to - w[0].from
}

fn ends_sentence(w: &Word) -> bool {
    let t = w.text.trim_end_matches(['"', '\'', ')', '”', '’']);
    const SHORT: [&str; 10] = ["Mr.", "Mrs.", "Ms.", "Dr.", "St.", "Jr.", "Sr.", "vs.", "e.g.", "i.e."];
    t.ends_with(['.', '!', '?', '…']) && !SHORT.contains(&t)
}

/// Where the second row starts, if one row is not enough: as even as possible, better after a comma. None if two rows
/// are too short.
fn second_row(w: &[Word]) -> Option<usize> {
    (1..w.len())
        .map(|i| (i, length(&w[..i]), length(&w[i..])))
        .filter(|(_, a, b)| *a <= ROW && *b <= ROW)
        .min_by_key(|(i, a, b)| a.abs_diff(*b) + if w[i - 1].text.ends_with([',', ';', ':', '.', '?', '!']) { 0 } else { 12 })
        .map(|(i, ..)| i)
}

fn fits(w: &[Word]) -> bool {
    lasts(w) <= LONGEST && (length(w) <= ROW || second_row(w).is_some()) || w.len() == 1
}

/// Cut until every part fits, near the middle, better at a comma or where the voice rests.
fn cut<'a>(w: &'a [Word], out: &mut Vec<&'a [Word]>) {
    if fits(w) {
        return out.push(w);
    }
    let cost = |i: usize| {
        let uneven = length(&w[..i]).abs_diff(length(&w[i..])) as f64 / length(w) as f64;
        let comma = if w[i - 1].text.ends_with([',', ';', ':']) { 0.35 } else { 0.0 };
        // "the" belongs to what comes after it.
        let torn = if HANGING.contains(&w[i - 1].text.to_lowercase().as_str()) { 0.2 } else { 0.0 };
        uneven - comma + torn - (w[i].from - w[i - 1].to).clamp(0.0, 0.5)
    };
    let at = (1..w.len()).min_by(|a, b| cost(*a).total_cmp(&cost(*b))).expect("two words or more");
    cut(&w[..at], out);
    cut(&w[at..], out);
}

fn join(w: &[Word]) -> String {
    w.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
}

/// `end` is where this part of the sound is over.
pub fn lines(words: &[Word], end: f64) -> Vec<Line> {
    let mut parts: Vec<&[Word]> = vec![];
    let mut start = 0;
    for i in 1..=words.len() {
        // A "Yes." shares its line with what follows at once.
        let over = i == words.len() || {
            let (rest, so_far) = (words[i].from - words[i - 1].to, words[i].from - words[start].from);
            rest > PAUSE || ends_sentence(&words[i - 1]) && (so_far > 1.2 || !fits(&words[start..=i]))
        };
        if over {
            cut(&words[start..i], &mut parts);
            start = i;
        }
    }
    let starts: Vec<f64> = parts.iter().skip(1).map(|p| p[0].from - GAP).chain([end]).collect();
    parts
        .iter()
        .zip(starts)
        .map(|(p, next)| {
            let (from, said) = (p[0].from, p[p.len() - 1].to);
            let text = match second_row(p).filter(|_| length(p) > ROW) {
                Some(i) => format!("{}\n{}", join(&p[..i]), join(&p[i..])),
                None => join(p),
            };
            Line { from, to: (said + LINGER).max(from + SHORTEST).min(next).max(from + 0.2), text }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words of 0.3 s each; "|" is a rest of two seconds.
    fn say(text: &str) -> Vec<Word> {
        let (mut all, mut t) = (vec![], 0.0);
        for w in text.split(' ') {
            if w == "|" {
                t += 2.0;
            } else {
                all.push(Word { from: t, to: t + 0.3, text: w.into() });
                t += 0.3;
            }
        }
        all
    }

    fn texts(text: &str) -> Vec<String> {
        lines(&say(text), 1000.0).into_iter().map(|l| l.text).collect()
    }

    #[test]
    fn sentences_and_rests_make_lines() {
        assert!(lines(&[], 5.0).is_empty());
        assert_eq!(texts("This is the first one. This is another one."), ["This is the first one.", "This is another one."]);
        assert_eq!(texts("Wait | what"), ["Wait", "what"]);
        assert_eq!(texts("Yes. I do think so."), ["Yes. I do think so."]);
        assert_eq!(texts("We will all go and see Mr. Smith today."), ["We will all go and see Mr. Smith today."]);
    }

    #[test]
    fn long_sentences_are_cut_so_that_they_fit() {
        let long = "and when the rain had finally stopped in the evening, we walked all the way down to the river to look at the water which had come up over the stones during that long and very dark night";
        let all = lines(&say(long), 1000.0);
        assert!(all.len() > 1);
        assert_eq!(all.iter().map(|l| l.text.replace('\n', " ")).collect::<Vec<_>>().join(" "), long);
        for l in &all {
            assert!(l.to - l.from <= LONGEST + LINGER && l.text.lines().count() <= 2 && l.text.lines().all(|r| r.chars().count() <= ROW), "{l:?}");
        }
        assert!(all.windows(2).all(|p| p[0].to <= p[1].from));
        let word = "a".repeat(200);
        assert_eq!(texts(&word), [word]);
    }

    #[test]
    fn a_line_never_goes_on_after_its_part() {
        let l = lines(&say("Good night"), 0.65);
        assert_eq!((l[0].from, l[0].to), (0.0, 0.65));
        assert_eq!(lines(&say("Good night"), 9.0)[0].to, 1.2);
    }
}
