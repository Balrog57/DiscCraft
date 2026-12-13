//! M6.835: the characters of a menu's text that its font lacks are set in a family that has them, the ones that a
//! subtitle takes ([`crate::subtitle`]), in the editor and on the disc.
//!
//! The text engine looks for such a character in its own few fonts and then only in the ones that something has read
//! before, so that the same text was drawn in the window of the editor and came out as boxes in a build, or the other
//! way round. Here the family is named, and does not depend on what was drawn earlier. Text that the engine sets
//! without a font of the computer but its own is laid out as before, byte for byte.

use std::ops::Range;
use std::sync::Arc;

use filmcraft_text::fonts::{self, Face};
use filmcraft_text::{Layout, ParagraphStyle, StyleRun, TextStyle, layout_rich};

use crate::subtitle::{bundled_font_has, fallback_faces, has_ink};

/// The face a style is set in.
fn face_of(style: &TextStyle) -> Arc<Face> {
    fonts::face(fonts::resolve(&style.family, &style.style).face)
}

/// What `known` has for `key`, which is found out the first time.
fn entry<K: PartialEq, V>(
    known: &mut Vec<(K, V)>,
    key: K,
    value: impl FnOnce() -> V,
) -> Option<&V> {
    let at = known.iter().position(|(other, _)| *other == key);
    let at = at.unwrap_or_else(|| {
        known.push((key, value()));
        known.len().saturating_sub(1)
    });
    known.get(at).map(|(_, value)| value)
}

/// The parts of `text` (byte ranges, from its start on) that `laid`, its layout in `style` and `runs`, has no glyph
/// for, or one from a font of the computer that the text does not name there.
fn lacking(text: &str, style: &TextStyle, runs: &[StyleRun], laid: &Layout) -> Vec<Range<usize>> {
    let one = runs.iter().all(|run| run.style.family == style.family);
    // The families a glyph is asked for in, and the faces the glyphs come from, each with the name of its family
    // (none for a font of the engine's own).
    let mut asked: Vec<(&str, String)> = Vec::new();
    let mut faces: Vec<(fonts::FaceId, Option<String>)> = Vec::new();
    let mut missing: Vec<usize> = Vec::new();
    for glyph in &laid.glyphs {
        let own = match one {
            true => style,
            false => style_at(style, runs, glyph.cluster).0,
        };
        let name = || face_of(own).info.family.clone();
        let own = entry(&mut asked, own.family.as_str(), name);
        let family = entry(&mut faces, glyph.face, || {
            let face = fonts::face(glyph.face);
            (face.info.origin == SYSTEM).then(|| face.info.family.clone())
        });
        let family = family.and_then(Option::as_ref);
        let foreign = family.is_some() && family != own;
        if glyph.id == 0 || foreign {
            missing.push(glyph.cluster);
        }
    }
    if missing.is_empty() {
        return Vec::new();
    }
    missing.sort_unstable();
    missing.dedup();
    let mut all: Vec<usize> = laid.glyphs.iter().map(|glyph| glyph.cluster).collect();
    all.sort_unstable();
    missing
        .into_iter()
        .filter_map(|start| {
            // Up to the next cluster: a letter with its marks, a pictograph put together from several.
            let next = all.get(all.partition_point(|at| *at <= start));
            let part = text.get(start..next.copied().unwrap_or(text.len()))?;
            let length = part.find(char::is_whitespace).unwrap_or(part.len());
            (length > 0).then(|| start..start.saturating_add(length))
        })
        .collect()
}

/// Where the text engine has the computer's fonts from (its own are "bundled").
const SYSTEM: &str = "system";

/// The style of the character at byte `at` of a text in `style` but for `runs` (a later one over an earlier), and the
/// number of its run.
fn style_at<'a>(
    style: &'a TextStyle,
    runs: &'a [StyleRun],
    at: usize,
) -> (&'a TextStyle, Option<usize>) {
    let run = runs.iter().rposition(|run| run.range.contains(&at));
    let own = run.and_then(|number| runs.get(number));
    (own.map_or(style, |run| &run.style), run)
}

/// The runs that set the characters of `text` which its fonts lack, as `laid` (its layout in `style` and `runs`)
/// shows, in a family that has them, each otherwise in the style it has. They go after `runs`.
pub(crate) fn runs(
    text: &str,
    style: &TextStyle,
    runs: &[StyleRun],
    laid: &Layout,
) -> Vec<StyleRun> {
    let lacking = lacking(text, style, runs, laid);
    if lacking.is_empty() {
        return Vec::new();
    }
    // The text's own family comes first, for a part of it that is in another one.
    let own = (style.family.clone(), face_of(style));
    let faces = || std::iter::once(&own).chain(fallback_faces());
    let has = |(family, face): &(String, Arc<Face>), part: &Range<usize>| {
        let mut characters = text.get(part.clone()).unwrap_or_default().chars();
        *family != style_at(style, runs, part.start).0.family
            && characters.all(|c| !has_ink(c) || face.has_char(c))
    };
    // One family for the letters when there is one that has them all, so that a word is not put together from two.
    let letters = |part: &&Range<usize>| {
        let first = text.get(part.start..).and_then(|rest| rest.chars().next());
        first.is_some_and(char::is_alphabetic)
    };
    let whole = faces().find(|face| lacking.iter().filter(letters).all(|part| has(face, part)));
    let mut last = whole;
    let mut borrowed: Vec<(Option<usize>, StyleRun)> = Vec::new();
    for part in lacking {
        let fits = |face: &&(String, Arc<Face>)| has(face, &part);
        let found = whole.filter(fits).or_else(|| last.filter(fits));
        let Some(family) = found.or_else(|| faces().find(fits)) else {
            continue;
        };
        last = Some(family);
        let (own, run) = style_at(style, runs, part.start);
        match borrowed.last_mut() {
            Some((set, before))
                if *set == run
                    && before.range.end == part.start
                    && before.style.family == family.0 =>
            {
                before.range.end = part.end;
            }
            _ => {
                let style = TextStyle {
                    family: family.0.clone(),
                    ..own.clone()
                };
                borrowed.push((run, StyleRun { range: part, style }));
            }
        }
    }
    borrowed.into_iter().map(|(_, run)| run).collect()
}

/// The layout of `text` in `style` but for `runs`, the last of which are `borrowed` ([`runs`]). Its lines are where
/// they would be with characters of its own fonts in their place: a font whose lines are higher does not push the
/// lines apart, which stand as far from each other as the text's leading says. (A vertical text's columns are placed
/// by the caller.)
pub(crate) fn lay_out(
    text: &str,
    style: &TextStyle,
    runs: &[StyleRun],
    borrowed: usize,
    paragraph: &ParagraphStyle,
) -> Layout {
    let mut laid = (*layout_rich(text, style, runs, paragraph)).clone();
    let (own, lent) = runs.split_at(runs.len().saturating_sub(borrowed));
    // The same text, byte for byte as long, with a letter that every font has for what is borrowed.
    let mut plain = String::with_capacity(text.len());
    for part in lent.iter().map(|run| &run.range) {
        plain.push_str(text.get(plain.len()..part.start).unwrap_or_default());
        plain.extend(std::iter::repeat_n('x', part.len()));
    }
    plain.push_str(text.get(plain.len()..).unwrap_or_default());
    let own = layout_rich(&plain, style, own, paragraph);
    if !laid.vertical && laid.lines.len() == own.lines.len() {
        keep_lines(&mut laid, &own);
    }
    laid
}

/// Puts the lines of `laid` where `own` has them.
fn keep_lines(laid: &mut Layout, own: &Layout) {
    let moves: Vec<(f32, f32)> = laid
        .lines
        .iter()
        .zip(&own.lines)
        .map(|(line, own)| (line.baseline, own.baseline - line.baseline))
        .collect();
    // An underline or a strikethrough goes with the line it is nearest to, and is as high and as thick as in the
    // text's own font, so that it is one line.
    for [_, top, _, bottom] in &mut laid.underlines {
        let middle = (*top + *bottom) / 2.0;
        let away = |(baseline, _): &&(f32, f32)| (baseline - middle).abs();
        let nearest = moves.iter().min_by(|a, b| away(a).total_cmp(&away(b)));
        let middle = middle + nearest.map_or(0.0, |(_, down)| *down);
        let away = |[_, top, _, bottom]: &&[f32; 4]| ((top + bottom) / 2.0 - middle).abs();
        let own = own.underlines.iter();
        if let Some(own) = own.min_by(|a, b| away(a).total_cmp(&away(b))) {
            (*top, *bottom) = (own[1], own[3]);
        }
    }
    for (line, (_, down)) in laid.lines.iter_mut().zip(&moves) {
        line.baseline += down;
        let glyphs = laid.glyphs.get_mut(line.glyphs.clone());
        for glyph in glyphs.unwrap_or_default() {
            glyph.y += down;
        }
    }
    (laid.bounds[1], laid.bounds[3]) = (own.bounds[1], own.bounds[3]);
}

/// The characters of `text`, set in `style` but for `runs`, that stay boxes as no font has them, each once.
pub(crate) fn missing(text: &str, style: &TextStyle, runs: &[StyleRun]) -> Vec<char> {
    let mut missing = Vec::new();
    let plain = face_of(style);
    for (at, c) in text.char_indices() {
        if has_ink(c)
            && !missing.contains(&c)
            && !plain.has_char(c)
            && !face_of(style_at(style, runs, at).0).has_char(c)
            && !fallback_faces().iter().any(|(_, face)| face.has_char(c))
            && !bundled_font_has(c)
        {
            missing.push(c);
        }
    }
    missing
}
