//! The fonts of Windows, mapped instead of read: they take no memory of their own beyond the parts in use,
//! and those are shared with every other program.

use egui::{FontFamily, FontId};
use memmap2::Mmap;
use std::{path::PathBuf, sync::Arc};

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

/// Text drawing knows how Arabic and Urdu letters join, but turns numbers and Latin words between them round as
/// well. So they are given to it the wrong way round.
pub fn readable(text: &str) -> std::borrow::Cow<'_, str> {
    let right_to_left = |c: char| matches!(c, '\u{590}'..='\u{8FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}');
    // Arabic digits are written from left to right too.
    let digit = |c: char| matches!(c, '\u{660}'..='\u{669}' | '\u{6F0}'..='\u{6F9}');
    if !text.chars().any(|c| right_to_left(c) && !digit(c)) {
        return text.into();
    }
    let strong = |c: char| digit(c) || (c.is_alphanumeric() && !right_to_left(c));
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        let all: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < all.len() {
            if !strong(all[i]) {
                out.push(all[i]);
                i += 1;
                continue;
            }
            // Up to the last letter or digit before the direction changes, with the spaces and points between.
            let stop = (i..all.len()).find(|k| (right_to_left(all[*k]) && !digit(all[*k])) || all[*k] == '\n').unwrap_or(all.len());
            let mut end = (i..stop).rfind(|k| strong(all[*k])).map_or(i + 1, |k| k + 1);
            if all.get(end) == Some(&'%') {
                end += 1;
            }
            out.extend(all[i..end].iter().rev());
            i = end;
        }
    }
    out.into()
}

/// `readable`, and broken into rows here. The text drawing would put the rows of Urdu in the wrong order.
pub fn rows(ui: &egui::Ui, text: &str, font: &FontId, width: f32) -> String {
    if matches!(readable(text), std::borrow::Cow::Borrowed(_)) {
        return text.into();
    }
    let wide = |t: &str| ui.fonts_mut(|f| f.layout_no_wrap(t.into(), font.clone(), egui::Color32::WHITE).size().x);
    let mut out: Vec<String> = vec![];
    for line in text.lines() {
        let mut row = String::new();
        for word in line.split_whitespace() {
            let longer = if row.is_empty() { word.to_string() } else { format!("{row} {word}") };
            if !row.is_empty() && wide(&longer) > width {
                out.push(std::mem::replace(&mut row, word.into()));
            } else {
                row = longer;
            }
        }
        out.push(row);
    }
    readable(&out.join("\n")).into_owned()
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
    use super::readable;

    #[test]
    fn numbers_and_names_in_urdu_are_turned_round() {
        assert_eq!(readable("Part 100%"), "Part 100%");
        assert_eq!(readable("یہ 100% ہے"), "یہ %001 ہے");
        assert_eq!(readable("یہ BBC News 24 ہے!"), "یہ 42 sweN CBB ہے!");
        assert_eq!(readable("۱۲ بجے\nOK"), "۲۱ بجے\nKO");
    }
}
