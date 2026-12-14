//! The fonts of Windows, mapped instead of read: they take no memory of their own beyond the parts in use,
//! and those are shared with every other program.

use egui::{
    epaint::text::ByteRangeExt,
    text::{ByteIndex, LayoutJob, LayoutSection, TextFormat},
    Color32, FontFamily, FontId,
};
use memmap2::Mmap;
use std::{ops::Range, path::PathBuf, sync::Arc};
use unicode_bidi::{bidi_class, BidiClass, BidiDataSource, ParagraphBidiInfo};

/// For other scripts and symbols, in the order in which they are tried.
const OTHERS: [&str; 5] = ["seguisym.ttf", "Nirmala.ttc", "malgun.ttf", "msyh.ttc", "YuGothR.ttc"];

fn get(name: &str) -> Option<&'static [u8]> {
    let folder = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or("C:\\Windows".into()).join("Fonts");
    let file = std::fs::File::open(folder.join(name)).ok()?;
    // Windows does not let anyone change a mapped file.
    let map = unsafe { Mmap::map(&file) }.ok()?;
    Some(&Box::leak(Box::new(map))[..])
}

/// For headings and buttons.
pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("strong".into()))
}

/// Written from right to left.
fn right_to_left(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}') && !digit(c)
}

/// The digits of Arabic and Urdu, and the points in their numbers, are written from left to right.
fn digit(c: char) -> bool {
    matches!(c, '\u{660}'..='\u{66C}' | '\u{6F0}'..='\u{6F9}')
}

/// Invisible, and only there to set the direction.
fn mark(c: char) -> bool {
    matches!(c, '\u{61C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// After an Arabic letter, "100%" and "2024-12-14" would be turned round as is usual in Arabic, but not in Urdu.
struct Classes;

impl BidiDataSource for Classes {
    fn bidi_class(&self, c: char) -> BidiClass {
        match bidi_class(c) {
            BidiClass::AL => BidiClass::R,
            other => other,
        }
    }
}

fn mirrored(c: char) -> char {
    const PAIRS: [(char, char); 6] = [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>'), ('«', '»'), ('‹', '›')];
    PAIRS.iter().find_map(|(a, b)| if c == *a { Some(*b) } else { (c == *b).then_some(*a) }).unwrap_or(c)
}

/// The text drawing puts the parts of a text side by side from left to right. In each part it takes the direction
/// of the first letter for all of it, and joins Arabic and Urdu letters only if that is one of them. So these are
/// the parts of these rows of one line, in the order in which they stand there, each with a single direction.
fn parts(line: &str, rows: &[Range<usize>]) -> Vec<Vec<String>> {
    let bidi = ParagraphBidiInfo::new_with_data_source(&Classes, line, None);
    let row = |row: &Range<usize>| {
        if row.is_empty() {
            return vec![];
        }
        let (levels, runs) = bidi.visual_runs(row.clone());
        let mut out: Vec<String> = vec![];
        for run in runs {
            let text = line[run.clone()].chars().filter(|c| !mark(*c));
            if levels[run.start].is_ltr() {
                let mut open = false;
                for c in text {
                    if open && !digit(c) {
                        out.last_mut().unwrap().push(c);
                    } else {
                        out.push(c.into());
                    }
                    open = !digit(c);
                }
                continue;
            }
            // Symbols come from another font, which makes them a part of their own in any case.
            let own = |c: char| right_to_left(c) || c.is_ascii() || matches!(c, '\u{A0}'..='\u{36F}' | '\u{2000}'..='\u{206F}');
            let mut groups: Vec<(bool, String)> = vec![];
            for c in text {
                match groups.last_mut() {
                    // What joins two symbols or changes one stays with them.
                    Some((of_text, g)) if *of_text == own(c) || (!*of_text && c == '\u{200D}') => g.push(c),
                    _ => groups.push((own(c), c.into())),
                }
            }
            for (of_text, g) in groups.into_iter().rev() {
                // Letters make the text drawing turn the part round, brackets too. Without any it has to be done here.
                if !of_text || g.chars().any(|c| right_to_left(c) && c.is_alphabetic()) {
                    out.push(g);
                } else {
                    out.extend(g.chars().rev().map(|c| mirrored(c).to_string()));
                }
            }
        }
        out
    };
    rows.iter().map(row).collect()
}

/// `LayoutJob::append` would make one part of those that look the same.
fn add(job: &mut LayoutJob, text: &str, format: TextFormat) {
    let start = job.text.len();
    job.text += text;
    job.sections.push(LayoutSection::new(ByteIndex(start)..ByteIndex(job.text.len()), format));
}

fn job(parts: &[String], font: &FontId, color: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    for p in parts {
        add(&mut job, p, TextFormat::simple(font.clone(), color));
    }
    job
}

/// Text to be drawn, with everything in its place if there is Arabic or Urdu in it.
pub fn readable(text: &str, font: &FontId, color: Color32) -> LayoutJob {
    if !text.chars().any(right_to_left) {
        return LayoutJob::simple(text.into(), font.clone(), color, f32::INFINITY);
    }
    let mut all = vec![];
    for line in text.lines() {
        if !all.is_empty() {
            all.push("\n".to_string());
        }
        all.extend(parts(line, std::slice::from_ref(&(0..line.len()))).remove(0));
    }
    job(&all, font, color)
}

/// `readable` on one row, cut off where it ends if it is too long. The text drawing would cut at the right, where
/// Urdu begins. It still does so for text without any.
pub fn one_row(ui: &egui::Ui, text: &str, font: &FontId, color: Color32, width: f32) -> LayoutJob {
    let wide = |t: &str| ui.fonts_mut(|f| f.layout_job(readable(t, font, color)).size().x);
    if text.chars().any(right_to_left) {
        readable(&cut(&text.replace(['\n', '\r'], " "), width, wide), font, color)
    } else {
        readable(text, font, color)
    }
}

/// As much of the start as there is room for.
fn cut(text: &str, width: f32, wide: impl Fn(&str) -> f32) -> String {
    if wide(text) <= width {
        return text.into();
    }
    let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).chain([text.len()]).collect();
    let short = |n: usize| format!("{}…", text[..ends[n]].trim_end());
    let (mut fits, mut too_long) = (0, ends.len());
    while too_long - fits > 1 {
        let middle = (fits + too_long) / 2;
        if wide(&short(middle)) <= width {
            fits = middle;
        } else {
            too_long = middle;
        }
    }
    short(fits)
}

/// `readable`, and broken into rows here. The text drawing would put the rows of Urdu in the wrong order.
/// Lines without any are not broken.
pub fn rows(ui: &egui::Ui, text: &str, font: &FontId, color: Color32, width: f32) -> Vec<LayoutJob> {
    let wide = |t: &str| ui.fonts_mut(|f| f.layout_job(readable(t, font, color)).size().x);
    let mut out = vec![];
    for line in text.lines() {
        if line.chars().any(right_to_left) {
            let space = wide("a a") - wide("aa");
            out.extend(parts(line, &broken(line, width, space, wide)).iter().map(|p| job(p, font, color)));
        } else {
            out.push(readable(line, font, color));
        }
    }
    out
}

/// Where the rows of this line are, without the spaces around them.
fn broken(line: &str, width: f32, space: f32, wide: impl Fn(&str) -> f32) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = vec![];
    let mut used = 0.0;
    for word in line.split_whitespace() {
        let from = word.as_ptr() as usize - line.as_ptr() as usize;
        let w = wide(word);
        match out.last_mut() {
            Some(row) if used + space + w <= width => {
                row.end = from + word.len();
                used += space + w;
            }
            _ => {
                out.push(from..from + word.len());
                used = w;
            }
        }
    }
    out
}

/// These rows as one text.
pub fn block(rows: Vec<LayoutJob>) -> LayoutJob {
    let mut out = LayoutJob::default();
    for (i, row) in rows.into_iter().enumerate() {
        if let Some(s) = row.sections.first().filter(|_| i > 0) {
            add(&mut out, "\n", s.format.clone());
        }
        for s in &row.sections {
            add(&mut out, &row.text[s.byte_range.as_usize()], s.format.clone());
        }
    }
    out
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let standard = fonts.families[&FontFamily::Proportional].clone();
    let mut add = |name: &str| {
        fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_static(get(name)?)));
        Some(name.to_string())
    };
    let others: Vec<String> = OTHERS.iter().filter_map(|f| add(f)).collect();
    let (regular, semibold) = (add("segoeui.ttf"), add("seguisb.ttf"));
    // The icon font has letters too, empty ones for its ligatures. So there must always be another font before it.
    let family = |main: Option<String>| -> Vec<String> {
        let main = main.or_else(|| standard.first().cloned());
        main.into_iter().chain(["phosphor".to_string()]).chain(others.clone()).chain(standard.clone()).collect()
    };
    let families = [(FontFamily::Proportional, family(regular)), (FontFamily::Name("strong".into()), family(semibold))];
    fonts.font_data.insert("phosphor".into(), Arc::new(egui_phosphor::Variant::Regular.font_data()));
    fonts.families.extend(families);
    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use super::{block, broken, cut, parts, readable, strong};
    use egui::{epaint::text::ByteRangeExt, text::LayoutJob};

    fn shown(line: &str) -> Vec<String> {
        parts(line, std::slice::from_ref(&(0..line.len()))).remove(0)
    }

    #[test]
    fn text_that_starts_with_latin_letters_goes_from_left_to_right() {
        assert_eq!(shown("zwei 'q' #1 اردو.mkv"), ["zwei 'q' #1 ", "اردو", ".mkv"]);
        assert_eq!(shown("Coke (Season 14) پسوڑی گانا [HD]"), ["Coke (Season 14) ", "پسوڑی گانا", " [HD]"]);
        assert_eq!(shown("He said یہ 24 ہے (really)"), ["He said ", " ہے", "24", "یہ ", " (really)"]);
    }

    #[test]
    fn text_that_starts_with_urdu_goes_from_right_to_left() {
        assert_eq!(shown("یہ 100% ہے"), [" ہے", "100%", "یہ "]);
        assert_eq!(shown("یہ 2024-12-14 ہے"), [" ہے", "2024-12-14", "یہ "]);
        assert_eq!(shown("یہ BBC News (London) 24 ہے!"), [" ہے!", "BBC News (London) 24", "یہ "]);
        assert_eq!(shown("100% اردو"), [" اردو", "100%"]);
        // Without Urdu beside it nothing turns the last bracket round, so it is the other one.
        assert_eq!(shown("ہے (BBC)"), ["(", "BBC", "ہے ("]);
    }

    #[test]
    fn digits_and_symbols_are_parts_of_their_own() {
        assert_eq!(shown("۱۲ بجے"), [" بجے", "۱", "۲"]);
        assert_eq!(shown("اردو 🎵 گانا"), [" گانا", "🎵", "اردو "]);
        // Marks for the direction are obeyed and left out.
        assert_eq!(shown("\u{200F}OK اردو"), [" اردو", "OK"]);
    }

    #[test]
    fn rows_keep_the_direction_of_their_line() {
        let line = "یہ ایک  Swoop Player ہے";
        let rows = broken(line, 12.0, 1.0, |w| w.chars().count() as f32);
        assert_eq!(rows.iter().map(|r| &line[r.clone()]).collect::<Vec<_>>(), ["یہ ایک  Swoop", "Player ہے"]);
        assert_eq!(parts(line, &rows), [vec!["Swoop", "یہ ایک  "], vec![" ہے", "Player"]]);
    }

    #[test]
    fn long_titles_lose_their_end() {
        let wide = |t: &str| t.chars().count() as f32;
        assert_eq!(cut("یہ ایک نام", 10.0, wide), "یہ ایک نام");
        assert_eq!(cut("یہ ایک نام", 8.0, wide), "یہ ایک…");
        assert_eq!(shown(&cut("یہ ایک نام", 8.0, wide)), ["یہ ایک…"]);
        assert_eq!(cut("OK یہ ایک", 6.0, wide), "OK یہ…");
        assert_eq!(cut("یہ", 0.0, wide), "…");
        assert_eq!(cut("", -1.0, wide), "…");
    }

    #[test]
    fn lines_stay_lines_and_parts_stay_parts() {
        let job = |t: &str| readable(t, &strong(15.0), egui::Color32::WHITE);
        let drawn = |j: LayoutJob| j.sections.iter().map(|s| j.text[s.byte_range.as_usize()].to_string()).collect::<Vec<_>>();
        assert_eq!(drawn(job("Part 100%\nTwo")), ["Part 100%\nTwo"]);
        assert_eq!(drawn(job("OK اردو\n\nیہ OK")), ["OK ", "اردو", "\n", "\n", "OK", "یہ "]);
        assert_eq!(drawn(block(vec![job("OK اردو"), job("Two")])), ["OK ", "اردو", "\n", "Two"]);
    }
}
