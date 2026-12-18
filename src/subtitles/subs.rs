//! Text that goes with the time: subtitles (SubRip, WebVTT) and lyrics (LRC).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Line {
    pub from: f64,
    pub to: f64,
    pub text: String,
}

/// "01:02:03,450", "02:03.45" or "2:03" as seconds.
fn time(t: &str) -> Option<f64> {
    let t = t.trim().replace(',', ".");
    t.split(':').try_fold(0.0, |all, p| p.trim().parse::<f64>().ok().map(|p| all * 60.0 + p)).filter(|_| t.contains(':'))
}

/// Without tags like <i> and {\an8}.
fn plain(line: &str) -> String {
    let (mut out, mut inside) = (String::new(), None);
    for c in line.chars() {
        match (c, inside) {
            ('<', None) => inside = Some('>'),
            ('{', None) => inside = Some('}'),
            (c, Some(end)) if c == end => inside = None,
            (_, Some(_)) => {}
            (c, None) => out.push(c),
        }
    }
    // A single "<" is not the start of a tag.
    let out = if inside.is_some() { line.to_string() } else { out };
    out.replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ").replace("&amp;", "&").trim().into()
}

pub fn parse(text: &str) -> Vec<Line> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n");
    let mut all: Vec<Line> = vec![];
    let mut lines = text.lines().peekable();
    while let Some(l) = lines.next() {
        let Some((from, to)) = l.split_once("-->") else { continue };
        let (Some(from), Some(to)) = (time(from), time(to.split_whitespace().next().unwrap_or(""))) else { continue };
        let mut said = vec![];
        while let Some(l) = lines.next_if(|l| !l.trim().is_empty() && !l.contains("-->")) {
            said.push(plain(l));
        }
        // Files without empty lines between: the number of the next one is not text.
        if lines.peek().is_some_and(|l| l.contains("-->")) && said.last().is_some_and(|l| l.parse::<u32>().is_ok()) {
            said.pop();
        }
        said.retain(|l| !l.is_empty());
        if !said.is_empty() && to > from {
            all.push(Line { from, to, text: said.join("\n") });
        }
    }
    all.sort_by(|a, b| a.from.total_cmp(&b.from));
    all
}

pub fn to_srt(all: &[Line]) -> String {
    let time = |t: f64| {
        let ms = (t * 1000.0).round() as u64;
        format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
    };
    all.iter().enumerate().map(|(i, l)| format!("{}\n{} --> {}\n{}\n\n", i + 1, time(l.from), time(l.to), l.text)).collect()
}

/// What is said at this time. Usually one line, but sometimes two people talk.
pub fn at(all: &[Line], t: f64) -> String {
    let end = all.partition_point(|l| l.from <= t);
    let now = all[end.saturating_sub(8)..end].iter().filter(|l| l.to > t).map(|l| l.text.as_str());
    let mut now: Vec<&str> = now.collect();
    now.dedup();
    now.join("\n")
}

/// Subtitles next to a video: "name.srt", "name.en.srt", also .vtt. With the part that tells the language.
pub fn beside(video: &Path) -> Vec<(String, PathBuf)> {
    let Some(stem) = video.file_stem().map(|s| s.to_string_lossy().to_lowercase()) else { return vec![] };
    let files = video.parent().and_then(|d| std::fs::read_dir(d).ok());
    let mut all: Vec<(String, PathBuf)> = files
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| {
            let name = f.file_name().to_string_lossy().to_lowercase();
            let rest = name.strip_suffix(".srt").or_else(|| name.strip_suffix(".vtt"))?.strip_prefix(&stem)?;
            (rest.is_empty() || rest.starts_with('.')).then(|| (rest.trim_start_matches('.').to_string(), f.path()))
        })
        .collect();
    all.sort();
    all
}

pub fn read(p: &Path) -> Vec<Line> {
    std::fs::read(p).map(|b| parse(&decode(&b))).unwrap_or_default()
}

/// Old files are often not UTF-8.
fn decode(b: &[u8]) -> String {
    let wide = |f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<_>>());
    match b {
        [0xFF, 0xFE, ..] => wide(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => wide(u16::from_be_bytes),
        _ => String::from_utf8(b.to_vec()).unwrap_or_else(|_| b.iter().map(|c| *c as char).collect()),
    }
}

/// Lyrics, with times if the file has any. Without them, all `from` are 0.
pub fn lyrics(text: &str) -> Vec<Line> {
    let mut all = vec![];
    for l in text.trim_start_matches('\u{feff}').lines() {
        let (mut rest, mut times) = (l.trim(), vec![]);
        while let Some((t, r)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some(t) = time(t) else { break };
            times.push(t);
            rest = r.trim_start();
        }
        // Things like [ar:Artist].
        if times.is_empty() && rest.starts_with('[') && rest.ends_with(']') && rest.contains(':') {
            continue;
        }
        if times.is_empty() {
            times.push(0.0);
        }
        all.extend(times.into_iter().map(|from| Line { from, to: 0.0, text: rest.into() }));
    }
    if all.iter().any(|l| l.from > 0.0) {
        all.sort_by(|a, b| a.from.total_cmp(&b.from));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subrip_and_webvtt_are_read() {
        let srt = "\u{feff}1\r\n00:00:01,000 --> 00:00:03,000\r\n<i>One &amp; two</i>\r\n{\\an8}three\r\n\r\n2\r\n00:00:02,500 --> 00:00:04,000\r\n5 < 6\r\n";
        let all = parse(srt);
        assert_eq!(all.len(), 2);
        assert_eq!(at(&all, 0.5), "");
        assert_eq!(at(&all, 1.0), "One & two\nthree");
        assert_eq!(at(&all, 2.7), "One & two\nthree\n5 < 6");
        assert_eq!(at(&all, 3.5), "5 < 6");
        assert_eq!(at(&all, 4.0), "");
        let vtt = parse("WEBVTT\n\n00:01.000 --> 00:02.000 align:start\nHi\n");
        assert_eq!(vtt, [Line { from: 1.0, to: 2.0, text: "Hi".into() }]);
        assert_eq!(parse("1\n0:0:1,0 --> 0:0:2,0\na\n2\n0:0:2,0 --> 0:0:3,0\nb").len(), 2);
        assert!(parse("nonsense --> more\n-->").is_empty());
    }

    #[test]
    fn what_is_written_is_read_the_same() {
        let all = [Line { from: 0.0, to: 1.5, text: "One\ntwo".into() }, Line { from: 3723.25, to: 3725.0, text: "3 < 4".into() }];
        assert!(to_srt(&all).contains("01:02:03,250 --> 01:02:05,000"));
        assert_eq!(parse(&to_srt(&all)), all);
    }

    #[test]
    fn lyrics_with_and_without_times() {
        let l = lyrics("[ar:Someone]\n[00:10.50]Second\n[00:01.00][00:20.00]Again");
        let said: Vec<_> = l.iter().map(|l| (l.from, l.text.as_str())).collect();
        assert_eq!(said, [(1.0, "Again"), (10.5, "Second"), (20.0, "Again")]);
        assert_eq!(lyrics("a\n\nb").iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["a", "", "b"]);
    }

    #[test]
    fn files_next_to_the_video_are_found() {
        let d = std::env::temp_dir().join("kinoro-subs");
        std::fs::create_dir_all(&d).unwrap();
        for f in ["A film.srt", "a Film.en.srt", "A film 2.srt", "A film.txt"] {
            std::fs::write(d.join(f), "").unwrap();
        }
        let found: Vec<String> = beside(&d.join("A film.mp4")).into_iter().map(|b| b.0).collect();
        assert_eq!(found, ["", "en"]);
        std::fs::remove_dir_all(d).unwrap();
    }
}
