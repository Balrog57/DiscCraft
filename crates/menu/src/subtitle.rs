//! SRT subtitle parsing and 2-bit subpicture rendering.

use crate::known_texts::KnownTexts;
use crate::{MenuError, families};
use disccraft_project::Tick;
use filmcraft_text::{
    Align, Caps, Layout, Mask, ParagraphStyle, StyleRun, TextStyle, fonts, layout_rich, render,
};
use std::borrow::Cow;
use std::ops::Range;
use std::sync::{Arc, OnceLock};

pub(crate) const MAX_SRT_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const MAX_CUES: usize = 20_000;
pub(crate) const TICKS_PER_MS: u64 = 254_016_000;

const FONT_DIVISOR: f32 = 18.0;
const MIN_FONT_SIZE: f32 = 16.0;
const BOTTOM_MARGIN: f32 = 0.08;
/// The title-safe inset on each side, as a part of the frame's width.
const SIDE_MARGIN: f32 = 0.10;

/// How much of a pixel a letter covers to fill it. What fills a pixel has the outline around it: a stem whose edge covered
/// just half of its pixels was filled there and had no outline on that side (M6.1069).
const FILL_THRESHOLD: f32 = 0.5;
/// The widest outline around a cue's letters, in pixels of an SD frame.
const MAX_OUTLINE: u8 = 4;
/// The lines of the frame an outline's width is given for, and of the tallest one it is drawn in as it is.
const SD_LINES: (u16, u16) = (480, 576);

const TRANSPARENT: u8 = 0;
const FILL: u8 = 1;
const OUTLINE: u8 = 2;
/// A pixel the letters cover only in part: drawn in the anti-alias colour, which softens their edges.
pub const ANTIALIAS: u8 = 3;
/// The least coverage that makes an anti-alias pixel.
const ANTIALIAS_THRESHOLD: f32 = 0.2;

/// The families asked, in this order, for characters the subtitles' own family lacks ([`fonts_for`]): those of
/// Windows, macOS and Linux that hold the other scripts, and pictographs.
const OTHER_FAMILIES: [&str; 35] = [
    // Vietnamese, Arabic, Hebrew, Armenian, Georgian.
    "Segoe UI",
    "Segoe UI Symbol",
    "Microsoft YaHei UI",
    "Microsoft YaHei",
    "Microsoft JhengHei UI",
    "Malgun Gothic",
    // Thai, Lao, Khmer; the scripts of India; those of Africa.
    "Leelawadee UI",
    "Nirmala UI",
    "Ebrima",
    "PingFang SC",
    "Apple SD Gothic Neo",
    "Geeza Pro",
    "Arial Hebrew",
    "Thonburi",
    "Kohinoor Devanagari",
    "Apple Symbols",
    "Arial Unicode MS",
    "Noto Sans",
    "Noto Sans CJK SC",
    "Noto Sans SC",
    "Noto Sans CJK TC",
    "Noto Sans TC",
    "Noto Sans CJK KR",
    "Noto Sans KR",
    "Noto Sans Arabic",
    "Noto Sans Hebrew",
    "Noto Sans Armenian",
    "Noto Sans Georgian",
    "Noto Sans Thai",
    "Noto Sans Devanagari",
    "Noto Sans Bengali",
    "Noto Sans Tamil",
    "Noto Sans Symbols2",
    "Noto Sans Symbols",
    "DejaVu Sans",
];

/// One parsed subtitle cue.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    /// First tick at which the cue is visible.
    pub start: Tick,
    /// First tick at which the cue is no longer visible.
    pub end: Tick,
    /// Cue text, with lines joined by `\n`.
    pub text: String,
    /// The cue's own colour group, stroke and place (the default for cues read from a file, but for a place an SRT
    /// gives with `{\an8}`).
    pub look: disccraft_project::CueLook,
    /// The picture the cue shows instead of its text (an image script's subtitle).
    pub image: Option<disccraft_project::CueImage>,
}

/// A rendered 2-bit subpicture bitmap.
#[derive(Clone, Debug, PartialEq)]
pub struct CueBitmap {
    /// Left edge in the frame.
    pub x: u16,
    /// Top edge in the frame.
    pub y: u16,
    /// Bitmap width.
    pub width: u16,
    /// Bitmap height, always even.
    pub height: u16,
    /// Row-major pixels: 0 transparent, 1 fill, 2 outline.
    pub pixels: Vec<u8>,
}

/// Parses SRT text into cues.
///
/// # Errors
///
/// Returns [`MenuError::Invalid`] when the input is too large, contains too
/// many cues, or contains a malformed timing line.
pub fn parse_srt(text: &str) -> Result<Vec<Cue>, MenuError> {
    if text.len() > MAX_SRT_BYTES {
        return Err(MenuError::Invalid("srt input is too large".to_string()));
    }

    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let body = &*with_line_feeds(body);
    let mut cues = Vec::new();
    let mut block: Vec<&str> = Vec::new();
    let mut block_no = 1usize;

    for raw_line in body.split('\n') {
        let line = raw_line.trim_end_matches('\r');

        if line.trim().is_empty() {
            if !block.is_empty() {
                process_block(&block, block_no, &mut cues, strip_tags_line)?;
                block_no = block_no
                    .checked_add(1)
                    .ok_or_else(|| MenuError::Invalid("too many srt blocks".to_string()))?;
                block.clear();
            }
            continue;
        }

        block.push(line);
    }

    if !block.is_empty() {
        process_block(&block, block_no, &mut cues, strip_tags_line)?;
    }
    keep_shown(&mut cues);

    if cues.len() > MAX_CUES {
        return Err(MenuError::Invalid("too many srt cues".to_string()));
    }

    cues.sort_by_key(|a| a.start);
    Ok(cues)
}

/// Renders cue text into a 2-bit subpicture bitmap.
///
/// # Errors
///
/// Returns [`MenuError::Invalid`] when the frame size is zero, the text is
/// empty, or the rendered cue has no visible pixels inside the frame.
pub fn render_cue(text: &str, frame_width: u16, frame_height: u16) -> Result<CueBitmap, MenuError> {
    render_cue_styled(text, frame_width, frame_height, CueStyle::default())
}

/// How a cue is drawn (Encore's subtitle Stroke and Alignment).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CueStyle {
    /// The outline around the letters, in pixels of an SD frame (0: none); in an HD one as many times wider as the
    /// letters are larger.
    pub outline: u8,
    /// Where the text sits between the top (0) and the bottom (100) of the subtitle area, in percent.
    pub vertical: u8,
    /// Which side the lines are set to: centred in the frame, or from an edge of the title-safe area.
    pub horizontal: disccraft_project::SubtitleJustify,
}

impl Default for CueStyle {
    /// A medium outline at the bottom.
    fn default() -> Self {
        Self {
            outline: 2,
            vertical: 100,
            horizontal: disccraft_project::SubtitleJustify::Center,
        }
    }
}

/// Whether a subtitle's text does not fit the subtitle area of a frame: wider than the title-safe width (a line
/// that cannot be broken) or, with its line breaks, taller than the title-safe height. Such
/// text reaches into the edges a television may hide, or off the frame. Text that cannot be laid out fits.
#[must_use]
pub fn cue_overflows(text: &str, frame_width: u16, frame_height: u16) -> bool {
    static KNOWN: KnownTexts<(u16, u16), bool> = KnownTexts::new();
    KNOWN.of(text, (frame_width, frame_height), || {
        overflows(text, frame_width, frame_height)
    })
}

/// [`cue_overflows`], laid out to see.
fn overflows(text: &str, frame_width: u16, frame_height: u16) -> bool {
    let text = drawn_text(text);
    if !text_shows(&text) || frame_width == 0 || frame_height == 0 {
        return false;
    }
    let safe_width = title_safe_width(frame_width);
    let [x0, y0, x1, y1] = lay_out(&text, Align::Center, frame_width, frame_height).bounds;
    let (width, height) = (x1 - x0, y1 - y0);
    if !width.is_finite() || !height.is_finite() {
        return false;
    }
    // The title-safe height as well: Encore's subtitle text frame is the title-safe box (80 % of the frame each
    // way; ten lines of the default size fit an NTSC frame), and its check reports text that runs out of it.
    let room = f32::from(frame_height) * (1.0 - 2.0 * SIDE_MARGIN);
    width > safe_width + 1.0 || height > room
}

/// [`render_cue`] with a chosen outline and vertical place.
///
/// # Errors
///
/// As [`render_cue`].
pub fn render_cue_styled(
    text: &str,
    frame_width: u16,
    frame_height: u16,
    cue_style: CueStyle,
) -> Result<CueBitmap, MenuError> {
    let outline = Outline::new(cue_style.outline, frame_height);
    if frame_width == 0 || frame_height == 0 {
        return Err(MenuError::Invalid(
            "frame dimensions must be non-zero".to_string(),
        ));
    }

    let text = drawn_text(text);

    if text.is_empty() {
        return Err(MenuError::Invalid("cue text is empty".to_string()));
    }

    let align = match cue_style.horizontal {
        disccraft_project::SubtitleJustify::Left => Align::Left,
        disccraft_project::SubtitleJustify::Center => Align::Center,
        disccraft_project::SubtitleJustify::Right => Align::Right,
    };
    let layout = lay_out(&text, align, frame_width, frame_height);
    if layout.glyphs.is_empty() {
        return Err(MenuError::Invalid(
            "cue text produced no glyphs".to_string(),
        ));
    }

    let [x0, y0, x1, y1] = layout.bounds;
    let frame_w_f = f32::from(frame_width);
    let frame_h_f = f32::from(frame_height);
    let text_w = x1 - x0;

    if !text_w.is_finite() {
        return Err(MenuError::Invalid("cue bounds are not finite".to_string()));
    }

    // Left and right stand on the title-safe edges (a tenth of the frame in from each side, as Encore's subtitle
    // text frame).
    let x = match cue_style.horizontal {
        disccraft_project::SubtitleJustify::Left => frame_w_f * SIDE_MARGIN - x0,
        disccraft_project::SubtitleJustify::Center => (frame_w_f - text_w) * 0.5 - x0,
        disccraft_project::SubtitleJustify::Right => frame_w_f * (1.0 - SIDE_MARGIN) - x1,
    };
    // The subtitle area leaves the same margin at the top and the bottom; at 100 % the text stands on its bottom.
    let top = frame_h_f * BOTTOM_MARGIN;
    let bottom = frame_h_f * (1.0 - BOTTOM_MARGIN);
    let room = bottom - top - (y1 - y0);
    let y = top + room * f32::from(cue_style.vertical.min(100)) / 100.0 - y0;

    if !x.is_finite() || !y.is_finite() {
        return Err(MenuError::Invalid(
            "cue placement is not finite".to_string(),
        ));
    }

    let (mask, mask_x, mask_y) = render::rasterize(&layout, &render::at(x, y));
    if mask.w == 0 || mask.h == 0 {
        return Err(MenuError::Invalid("cue produced no pixels".to_string()));
    }

    let radius = outline.radius();
    let bbox = bounding_box(&mask, mask_x, mask_y, (frame_width, frame_height), radius)?;
    let pixels = rasterize_pixels(&mask, mask_x, mask_y, &bbox, &outline)?;

    Ok(CueBitmap {
        x: bbox.x,
        y: bbox.y,
        width: bbox.width,
        height: bbox.height,
        pixels,
    })
}

/// The most a channel of a picture subtitle's pixel may differ from a mapped colour and still be taken as that
/// colour (pictures saved with a little noise, as JPEG pictures are).
const IMAGE_COLOR_TOLERANCE: u8 = 24;

/// A cue as a 2-bit subpicture: its picture when it has one ([`render_image_cue`]), else its text drawn in
/// `style` ([`render_cue_styled`]).
///
/// # Errors
///
/// As those two.
pub fn render_any_cue(
    cue: &Cue,
    frame_width: u16,
    frame_height: u16,
    style: CueStyle,
) -> Result<CueBitmap, MenuError> {
    match &cue.image {
        Some(image) => render_image_cue(image, frame_width, frame_height),
        None => render_cue_styled(&cue.text, frame_width, frame_height, style),
    }
}

/// Whether a cue has something to show: a picture, or text that is not blank (a subtitle added in the Monitor and
/// not typed yet has none).
#[must_use]
pub fn cue_shows(cue: &Cue) -> bool {
    cue.image.is_some() || text_shows(&cue.text)
}

/// Whether a subtitle's text has a character to draw: not only spaces, formatting tags and characters without a
/// picture of their own (subtitle files from the web have cues of a lone zero-width space, for one).
#[must_use]
pub fn text_shows(text: &str) -> bool {
    drawn_text(text).chars().any(has_ink)
}

/// The most of a subtitle that is drawn, characters and lines: what `subtitle.setCue` takes (2,000 characters), and far
/// more lines than a frame has.
const MOST_DRAWN: (usize, usize) = (2_000, 100);

/// A subtitle's text as it is drawn: without its formatting tags, and without the variation selectors that ask for
/// a colour or a plain pictograph (a disc has the one kind, and most fonts have no glyph for them).
///
/// M6.995: no more of it than [`MOST_DRAWN`]: a damaged file's cue of a megabyte took gigabytes of memory.
fn drawn_text(text: &str) -> String {
    let text = strip_tags_text(text.strip_prefix('\u{feff}').unwrap_or(text));
    crate::wrap::drawn_part(&text, MOST_DRAWN.0, MOST_DRAWN.1)
        .chars()
        .filter(|c| !matches!(c, '\u{fe00}'..='\u{fe0f}'))
        .filter(|c| *c == '\n' || !c.is_control())
        .collect()
}

/// Whether the character is drawn: not a space, a control or formatting character, or a blank that Unicode counts
/// as a letter or a symbol (the Hangul fillers, the empty Braille pattern).
pub(crate) fn has_ink(c: char) -> bool {
    !c.is_whitespace()
        && !c.is_control()
        && !matches!(
            c,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{2800}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}

/// The width a subtitle's lines are broken to: the title-safe area, as the text frame of Encore's subtitles.
fn title_safe_width(frame_width: u16) -> f32 {
    f32::from(frame_width) * (1.0 - 2.0 * SIDE_MARGIN)
}

/// A subtitle's text in lines no wider than the title-safe area, each character in a family that has it.
fn lay_out(text: &str, align: Align, frame_width: u16, frame_height: u16) -> Arc<Layout> {
    #[cfg(test)]
    tests::LAID_OUT.with(|count| count.set(count.get() + 1));
    let size = font_size(frame_height);
    let ((family, _), others) = fonts_for(text);
    let runs: Vec<StyleRun> = others
        .into_iter()
        .map(|(range, family)| StyleRun {
            range,
            style: text_style(family, size),
        })
        .collect();
    let para = ParagraphStyle {
        align,
        width: Some(title_safe_width(frame_width)),
        ..ParagraphStyle::default()
    };
    layout_rich(text, &text_style(family, size), &runs, &para)
}

/// The family a subtitle's text is drawn in, and the parts of it (byte ranges) drawn in another.
///
/// M6.807: [`own_face`]'s is a Japanese family; what it lacks (Arabic, Korean, Thai, the simplified characters
/// of Chinese, pictographs) came out as boxes. Text with letters it lacks is drawn whole in the first of
/// [`OTHER_FAMILIES`] that has all its letters, so that a word is not put together from two families; what is still
/// missing (a pictograph, a second script) is drawn in the first that has it.
fn fonts_for(
    text: &str,
) -> (
    &'static (&'static str, Arc<fonts::Face>),
    Vec<(Range<usize>, &'static str)>,
) {
    let mut own = own_face();
    let lacks = |face: &fonts::Face, c: char| has_ink(c) && !face.has_char(c);
    if !text.chars().any(|c| lacks(&own.1, c)) {
        return (own, Vec::new());
    }
    let others = other_faces();
    let letters = || text.chars().filter(|c| c.is_alphabetic());
    if letters().any(|c| lacks(&own.1, c))
        && let Some(other) = others
            .iter()
            .find(|(_, other)| !letters().any(|c| lacks(other, c)))
    {
        own = other;
    }
    let mut runs: Vec<(Range<usize>, &'static str)> = Vec::new();
    let mut last: Option<&(&'static str, Arc<fonts::Face>)> = None;
    for (at, c) in text.char_indices() {
        if !lacks(&own.1, c) {
            continue;
        }
        // The family of the characters before it when it has this one too.
        let found = last
            .filter(|(_, other)| other.has_char(c))
            .or_else(|| others.iter().find(|(_, other)| other.has_char(c)));
        let Some(other) = found else { continue };
        last = Some(other);
        let end = at.saturating_add(c.len_utf8());
        match runs.last_mut() {
            Some((range, name)) if range.end == at && *name == other.0 => range.end = end,
            _ => runs.push((at..end, other.0)),
        }
    }
    (own, runs)
}

/// The characters of a subtitle's text that no font it is drawn in has, each once: they are boxes on the disc.
#[must_use]
pub fn characters_without_a_font(text: &str) -> Vec<char> {
    static KNOWN: KnownTexts<(), Vec<char>> = KnownTexts::new();
    KNOWN.of(text, (), || missing_characters(text))
}

/// [`characters_without_a_font`], asked of the fonts.
fn missing_characters(text: &str) -> Vec<char> {
    let text = drawn_text(text);
    let ((_, face), others) = fonts_for(&text);
    let mut found = Vec::new();
    for (at, c) in text.char_indices() {
        if has_ink(c)
            && !face.has_char(c)
            && !others.iter().any(|(range, _)| range.contains(&at))
            && !bundled_font_has(c)
            && !found.contains(&c)
        {
            found.push(c);
        }
    }
    found
}

/// The faces of [`OTHER_FAMILIES`] this computer has.
fn other_faces() -> &'static [(&'static str, Arc<fonts::Face>)] {
    static FACES: OnceLock<Vec<(&'static str, Arc<fonts::Face>)>> = OnceLock::new();
    FACES.get_or_init(|| {
        let _ = families::all();
        OTHER_FAMILIES
            .into_iter()
            .filter_map(|family| {
                let found = fonts::resolve(family, "Regular");
                (!found.missing).then(|| (family, fonts::face(found.face)))
            })
            .collect()
    })
}

/// The families a menu's text takes the characters from that its own font lacks, in this order: the subtitles' own,
/// then those of [`OTHER_FAMILIES`] this computer has (M6.835).
pub(crate) fn fallback_faces() -> &'static [(String, Arc<fonts::Face>)] {
    static FACES: OnceLock<Vec<(String, Arc<fonts::Face>)>> = OnceLock::new();
    FACES.get_or_init(|| {
        std::iter::once(own_face())
            .chain(other_faces())
            .map(|(family, face)| ((*family).to_owned(), Arc::clone(face)))
            .collect()
    })
}

/// Whether one of the fonts that come with the text engine has the character. It draws a character that the chosen
/// font lacks in them by itself.
pub(crate) fn bundled_font_has(c: char) -> bool {
    static FACES: OnceLock<Vec<Arc<fonts::Face>>> = OnceLock::new();
    let faces = FACES.get_or_init(|| {
        let faces = fonts::all_faces().into_iter();
        faces.filter(|face| face.info.origin == "bundled").collect()
    });
    faces.iter().any(|face| face.has_char(c))
}

/// Draws a picture subtitle (Encore's image script and FAB image script) as a 2-bit subpicture. The picture's
/// top left corner stands at the left top of its area, and what runs past the area or the frame is cut. As in
/// Encore's Map Colors, pixels of the background colour are transparent, those of the fill and the outline colour
/// are drawn in the colour group's fill and stroke, and any other colour is transparent (so are pixels less than
/// half opaque).
///
/// # Errors
///
/// When the frame size is zero, the picture cannot be read, or none of its pixels in the frame is the fill or the
/// outline colour.
pub fn render_image_cue(
    image: &disccraft_project::CueImage,
    frame_width: u16,
    frame_height: u16,
) -> Result<CueBitmap, MenuError> {
    if frame_width == 0 || frame_height == 0 {
        return Err(MenuError::Invalid(
            "frame dimensions must be non-zero".to_string(),
        ));
    }
    let picture = disccraft_photo::load_image(std::path::Path::new(&image.path))
        .map_err(|error| MenuError::Invalid(format!("subtitle picture {}: {error}", image.path)))?;
    let [left, top, right, bottom] = image.area;
    let width = u32::from(right.min(frame_width).saturating_sub(left)).min(picture.width);
    let height = u32::from(bottom.min(frame_height).saturating_sub(top)).min(picture.height);
    // Each pixel of the part in the frame, and the box around the ones drawn.
    let mut values = Vec::new();
    let mut drawn: Option<(u32, u32, u32, u32)> = None;
    for y in 0..height {
        for x in 0..width {
            let value = usize::try_from(u64::from(y) * u64::from(picture.width) + u64::from(x))
                .ok()
                .and_then(|index| index.checked_mul(4))
                .and_then(|index| picture.rgba.get(index..index.saturating_add(4)))
                .map_or(TRANSPARENT, |pixel| image_pixel_value(pixel, &image.colors));
            values.push(value);
            if value != TRANSPARENT {
                drawn = Some(match drawn {
                    None => (x, y, x, y),
                    Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
                });
            }
        }
    }
    let Some((x0, y0, x1, y1)) = drawn else {
        return Err(MenuError::Invalid(format!(
            "subtitle picture {}: none of its pixels in the frame is the fill or the outline colour",
            image.path
        )));
    };
    let too_big = || MenuError::Invalid(format!("subtitle picture {} is too large", image.path));
    let box_width = u16::try_from(x1 - x0 + 1).map_err(|_| too_big())?;
    let box_height = u16::try_from(y1 - y0 + 1).map_err(|_| too_big())?;
    let x = left.saturating_add(u16::try_from(x0).map_err(|_| too_big())?);
    let first_row = top.saturating_add(u16::try_from(y0).map_err(|_| too_big())?);
    let (y, rows) = make_even_height(first_row, box_height, frame_height);
    let mut pixels = Vec::with_capacity(usize::from(box_width) * usize::from(rows));
    for row in 0..rows {
        // The rows of the box in the picture; a row added to make the height even is transparent.
        let source = i64::from(y) + i64::from(row) - i64::from(top);
        let start = u64::try_from(source)
            .ok()
            .filter(|source| *source < u64::from(height))
            .and_then(|source| usize::try_from(source * u64::from(width) + u64::from(x0)).ok());
        match start
            .and_then(|start| values.get(start..start.saturating_add(usize::from(box_width))))
        {
            Some(line) => pixels.extend_from_slice(line),
            None => pixels.resize(
                pixels.len().saturating_add(usize::from(box_width)),
                TRANSPARENT,
            ),
        }
    }
    Ok(CueBitmap {
        x,
        y,
        width: box_width,
        height: rows,
        pixels,
    })
}

/// A picture subtitle's file as RGBA pixels (width, height, row-major RGBA), for Map Colors to show and sample.
///
/// # Errors
///
/// When the picture cannot be read.
pub fn load_picture(path: &std::path::Path) -> Result<(u32, u32, Vec<u8>), MenuError> {
    let picture = disccraft_photo::load_image(path)
        .map_err(|error| MenuError::Invalid(format!("{}: {error}", path.display())))?;
    Ok((picture.width, picture.height, picture.rgba))
}

/// The subpicture value of one RGBA pixel of a picture subtitle: the nearest of the three mapped colours within
/// [`IMAGE_COLOR_TOLERANCE`] (the background first on a tie), transparent for any other colour: 0 transparent,
/// 1 the fill, 2 the outline.
#[must_use]
pub fn image_pixel_value(pixel: &[u8], colors: &disccraft_project::ImageCueColors) -> u8 {
    let (Some(&red), Some(&green), Some(&blue), Some(&alpha)) =
        (pixel.first(), pixel.get(1), pixel.get(2), pixel.get(3))
    else {
        return TRANSPARENT;
    };
    if alpha < 128 {
        return TRANSPARENT;
    }
    let distance = |color: [u8; 3]| {
        red.abs_diff(color[0])
            .max(green.abs_diff(color[1]))
            .max(blue.abs_diff(color[2]))
    };
    [
        (colors.background, TRANSPARENT),
        (colors.fill, FILL),
        (colors.outline, OUTLINE),
    ]
    .into_iter()
    .map(|(color, value)| (distance(color), value))
    .filter(|(distance, _)| *distance <= IMAGE_COLOR_TOLERANCE)
    .min_by_key(|(distance, _)| *distance)
    .map_or(TRANSPARENT, |(_, value)| value)
}

/// Encore's Map Colors before anything is picked: the picture's commonest colour is the background, the next the
/// fill and the next the outline (colours closer than the tolerance count as one). In a picture with transparent
/// pixels the commonest opaque colour is the fill and the next the outline, and the background is a colour the
/// picture does not use. A missing colour is the fill's.
///
/// # Errors
///
/// When the picture cannot be read.
pub fn guess_image_colors(
    path: &std::path::Path,
) -> Result<disccraft_project::ImageCueColors, MenuError> {
    let picture = disccraft_photo::load_image(path)
        .map_err(|error| MenuError::Invalid(format!("{}: {error}", path.display())))?;
    let mut counts: std::collections::HashMap<[u8; 3], u64> = std::collections::HashMap::new();
    let mut transparent = false;
    for &[red, green, blue, alpha] in picture.rgba.as_chunks::<4>().0 {
        if alpha < 128 {
            transparent = true;
        } else {
            let count = counts.entry([red, green, blue]).or_insert(0);
            *count = count.saturating_add(1);
        }
    }
    let mut colors: Vec<([u8; 3], u64)> = counts.into_iter().collect();
    colors.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let near = |a: [u8; 3], b: [u8; 3]| {
        a.iter()
            .zip(b)
            .all(|(x, y)| x.abs_diff(y) <= IMAGE_COLOR_TOLERANCE)
    };
    let mut picked: Vec<[u8; 3]> = Vec::new();
    for (color, _) in colors {
        if picked.len() == 3 {
            break;
        }
        if !picked.iter().any(|chosen| near(*chosen, color)) {
            picked.push(color);
        }
    }
    let at = |index: usize| picked.get(index).copied();
    let (background, fill, outline) = if transparent {
        let fill = at(0).unwrap_or([255, 255, 255]);
        let outline = at(1).unwrap_or(fill);
        // A colour far from both, so that no opaque pixel is taken for the background.
        let unused = [
            [0, 255, 0],
            [255, 0, 255],
            [0, 0, 255],
            [255, 0, 0],
            [0, 255, 255],
            [255, 255, 0],
        ]
        .into_iter()
        .find(|color| !near(*color, fill) && !near(*color, outline))
        .unwrap_or([0, 255, 0]);
        (unused, fill, outline)
    } else {
        let background = at(0).unwrap_or([0, 0, 0]);
        let fill = at(1).unwrap_or(background);
        (background, fill, at(2).unwrap_or(fill))
    };
    Ok(disccraft_project::ImageCueColors {
        background,
        fill,
        outline,
    })
}

/// A text whose lines end with a lone carriage return (old Macintosh files) with line feeds; any other as it is.
pub(crate) fn with_line_feeds(text: &str) -> Cow<'_, str> {
    if text.contains('\r') && !text.contains('\n') {
        Cow::Owned(text.replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

/// Reads a block of lines (between two empty lines) as a cue, or as several when no empty line parts them. `clean`
/// takes the formatting out of a line of text.
pub(crate) fn process_block(
    lines: &[&str],
    block_no: usize,
    cues: &mut Vec<Cue>,
    clean: fn(&str) -> String,
) -> Result<(), MenuError> {
    let mut rest = lines;
    while !rest.is_empty() {
        rest = process_cue(rest, block_no, cues, clean)?;
    }
    Ok(())
}

/// Reads the first cue of a block's `lines` and returns the lines of the next one.
fn process_cue<'a, 'b>(
    lines: &'a [&'b str],
    block_no: usize,
    cues: &mut Vec<Cue>,
    clean: fn(&str) -> String,
) -> Result<&'a [&'b str], MenuError> {
    // M6.749: lines that are no cue's own are the text of the cue before them, as other players read them: a block
    // with no timing line (cut off from its cue by an empty line), and lines above a cue's number. The whole file
    // was refused. Before the first cue they still make the file no subtitle file.
    let Some(timing_index) = find_timing_index(lines) else {
        return match cues.last_mut() {
            Some(cue) => {
                append_lines(cue, lines, clean);
                Ok(&[])
            }
            None => Err(MenuError::Invalid(format!(
                "block {block_no}: missing timing line"
            ))),
        };
    };
    if let (Some(cue), Some(above)) = (cues.last_mut(), lines.get(..timing_index.saturating_sub(1)))
    {
        append_lines(cue, above, clean);
    }

    let timing_line = lines.get(timing_index).copied().unwrap_or_default();
    let (start, end) = parse_timing(timing_line, block_no)?;
    let below = lines
        .get(timing_index.saturating_add(1)..)
        .unwrap_or_default();
    // M6.808: another cue's timing line with no empty line before it, and the number above that line.
    let next = below
        .iter()
        .position(|line| parse_timing(line, block_no).is_ok())
        .map_or(below.len(), |timing| {
            timing
                .checked_sub(1)
                .filter(|number| {
                    below.get(*number).is_some_and(|line| {
                        line.trim().chars().all(|c| c.is_ascii_digit()) && !line.trim().is_empty()
                    })
                })
                .unwrap_or(timing)
        });
    let (text, next) = below.split_at_checked(next).unwrap_or((below, &[]));

    // Kept even with no text or no length, so that the lines after an empty line find their cue; such cues are left
    // out once the file is read ([`keep_shown`]).
    let mut look = override_look(text);
    if look == disccraft_project::CueLook::default() {
        look = settings_look(timing_line, text.len());
    }
    let mut cue = Cue {
        start,
        end,
        text: String::new(),
        look,
        image: None,
    };
    append_lines(&mut cue, text, clean);
    cues.push(cue);

    if cues.len() > MAX_CUES {
        return Err(MenuError::Invalid("too many srt cues".to_string()));
    }

    Ok(next)
}

/// Adds `lines` to `cue`'s text, a line each, without their formatting (`clean`) and empty lines.
fn append_lines(cue: &mut Cue, lines: &[&str], clean: fn(&str) -> String) {
    for line in lines {
        let cleaned = clean(line);
        for part in cleaned.split('\n').map(str::trim) {
            if part.is_empty() {
                continue;
            }
            if !cue.text.is_empty() {
                cue.text.push('\n');
            }
            cue.text.push_str(part);
        }
    }
}

/// Leaves out the cues [`process_block`] kept that show nothing: no text, or no length.
pub(crate) fn keep_shown(cues: &mut Vec<Cue>) {
    cues.retain(|cue| cue.end > cue.start && !cue.text.is_empty());
}

fn find_timing_index(lines: &[&str]) -> Option<usize> {
    lines.iter().position(|line| line.contains("-->"))
}

fn parse_timing(line: &str, block_no: usize) -> Result<(Tick, Tick), MenuError> {
    let malformed = || MenuError::Invalid(format!("block {block_no}: malformed timing line"));

    let (start_part, end_part) = line.split_once("-->").ok_or_else(malformed)?;
    let start_ms = parse_cue_time(start_part).ok_or_else(malformed)?;
    // Behind the end come a WebVTT cue's settings (`line:0`) or an SRT's box (`X1:100 ...`).
    let end_part = end_part.trim_start();
    let end_length = end_part
        .char_indices()
        .find(|&(at, c)| {
            !(c.is_whitespace() || c.is_ascii_digit() || ":,.".contains(c) || (at == 0 && c == '-'))
        })
        .map_or(end_part.len(), |(at, _)| at);
    let end_ms = end_part
        .get(..end_length)
        .and_then(parse_cue_time)
        .ok_or_else(malformed)?;

    let start = tick_from_ms(start_ms)
        .ok_or_else(|| MenuError::Invalid(format!("block {block_no}: timing overflow")))?;
    let end = tick_from_ms(end_ms)
        .ok_or_else(|| MenuError::Invalid(format!("block {block_no}: timing overflow")))?;

    Ok((start, end))
}

/// A cue's time in milliseconds, also as careless tools write it (M6.808; each of these refused the whole file):
/// without a fraction (`00:00:05`), with spaces inside (`00: 00: 05, 000`), or before the start of the video
/// (`-00:00:01,000`, from subtitles shifted too far), which counts as the start.
fn parse_cue_time(text: &str) -> Option<u64> {
    let mut time: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let negative = time.starts_with('-');
    if negative {
        time.remove(0);
    }
    if !time.contains([',', '.']) {
        time.push_str(",000");
    }
    let milliseconds = parse_time(&time)?;
    Some(if negative { 0 } else { milliseconds })
}

/// `HH:MM:SS,mmm` (SRT) or `HH:MM:SS.mmm` / `MM:SS.mmm` (WebVTT) as a tick count.
pub(crate) fn parse_srt_time_ticks(s: &str) -> Option<Tick> {
    tick_from_ms(parse_time(s)?)
}

fn parse_time(s: &str) -> Option<u64> {
    let parts: Vec<&str> = s.split(':').collect();
    // WebVTT may leave the hours out.
    let (h, m, sec) = match parts.as_slice() {
        [h, m, sec] => (*h, *m, *sec),
        [m, sec] => ("0", *m, *sec),
        _ => return None,
    };

    let (sec_str, ms_str) = sec.split_once(',').or_else(|| sec.split_once('.'))?;

    let h = parse_u64(h)?;
    let m = parse_u64(m)?;
    let sec_num = parse_u64(sec_str)?;
    let ms = parse_u64(ms_str)?;

    if m >= 60 || sec_num >= 60 || ms >= 1000 {
        return None;
    }

    h.checked_mul(60)?
        .checked_add(m)?
        .checked_mul(60)?
        .checked_add(sec_num)?
        .checked_mul(1000)?
        .checked_add(ms)
}

fn parse_u64(s: &str) -> Option<u64> {
    s.parse::<u64>().ok()
}

fn tick_from_ms(ms: u64) -> Option<Tick> {
    let ticks = ms.checked_mul(TICKS_PER_MS)?;
    Some(Tick(i64::try_from(ticks).ok()?))
}

fn font_size(frame_height: u16) -> f32 {
    let size = f32::from(frame_height) / FONT_DIVISOR;
    if size.is_finite() && size >= MIN_FONT_SIZE {
        size
    } else {
        MIN_FONT_SIZE
    }
}

fn text_style(family: &str, size: f32) -> TextStyle {
    TextStyle {
        family: family.to_string(),
        style: String::from("Regular"),
        size,
        tracking: 0.0,
        kerning: true,
        ligatures: true,
        baseline_shift: 0.0,
        faux_bold: false,
        faux_italic: false,
        caps: Caps::Normal,
        underline: false,
        strikethrough: false,
    }
}

/// The family subtitles are drawn in, with its regular face.
fn own_face() -> &'static (&'static str, Arc<fonts::Face>) {
    static FACE: OnceLock<(&'static str, Arc<fonts::Face>)> = OnceLock::new();
    FACE.get_or_init(|| {
        let family = families::own();
        (family, fonts::face(fonts::resolve(family, "Regular").face))
    })
}

pub(crate) fn strip_tags_text(text: &str) -> String {
    let mut out = String::new();

    for line in text.split('\n') {
        let stripped = strip_tags_line(line.trim_end_matches('\r'))
            .trim()
            .to_string();
        if stripped.is_empty() {
            continue;
        }

        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&stripped);
    }

    out
}

/// A line of text without its formatting: SRT's tags (`<i>`, `<font ...>`), a `<br>` as a line break, and the
/// override blocks of ASS that many SRT files carry (`{\an8}`). Other text in brackets stays (`<laughs>`, `{note}`).
pub(crate) fn strip_tags_line(line: &str) -> String {
    let line = without_overrides(line);
    let mut out = String::new();
    let mut rest = &*line;

    while let Some(pos) = rest.find('<') {
        if let Some(before) = rest.get(..pos) {
            out.push_str(before);
        }

        let Some(after) = rest.get(pos..) else {
            break;
        };

        // No tag (`I <3 you`; M6.808: the line came out twice).
        let Some(tag_end) = after.find('>') else {
            rest = after;
            break;
        };

        let tag = after.get(1..tag_end).unwrap_or_default();
        if is_line_break(tag) {
            out.push('\n');
        } else if !is_known_tag(tag) {
            out.push('<');
            out.push_str(tag);
            out.push('>');
        }

        let Some(next_start) = tag_end.checked_add(1) else {
            break;
        };

        rest = after.get(next_start..).unwrap_or_default();
    }

    out.push_str(rest);
    out
}

fn is_known_tag(tag: &str) -> bool {
    let name = tag.split_whitespace().next().unwrap_or_default();
    let name = name.strip_prefix('/').unwrap_or(name);

    ["i", "b", "u", "s", "strike", "font"]
        .iter()
        .any(|known| name.eq_ignore_ascii_case(known))
}

fn is_line_break(tag: &str) -> bool {
    tag.trim_end_matches('/')
        .trim_end()
        .eq_ignore_ascii_case("br")
}

/// Where the next ASS override block (`{\...}`) of `text` begins and ends (byte offsets, the brackets included).
fn next_override(text: &str) -> Option<Range<usize>> {
    let start = text.find("{\\")?;
    let length = text.get(start..)?.find('}')?;
    Some(start..start.checked_add(length)?.checked_add(1)?)
}

/// `text` without its ASS override blocks.
pub(crate) fn without_overrides(text: &str) -> Cow<'_, str> {
    if next_override(text).is_none() {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(block) = next_override(rest) {
        out.push_str(rest.get(..block.start).unwrap_or_default());
        rest = rest.get(block.end..).unwrap_or_default();
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// M6.834: the place that the settings behind a WebVTT cue's times give it (W3C WebVTT, "WebVTT cue settings"), as
/// near as a subtitle's look has it: `line:` is where its first line stands from the top (a part of the picture's
/// height, or a number of lines, from the bottom up when negative), and `position:` with `align:` which side. Nothing
/// for the usual place, at the bottom in the middle, nor for vertical text.
fn settings_look(timing: &str, lines: usize) -> disccraft_project::CueLook {
    use disccraft_project::SubtitleJustify;
    let mut look = disccraft_project::CueLook::default();
    let behind = timing.split_once("-->").map_or("", |(_, end)| end);
    let settings = behind
        .split_whitespace()
        .filter_map(|setting| setting.split_once(':'));
    // A value, and the alignment that may follow it (`50%,center`).
    let (mut line, mut position, mut align) = (None, None, "center");
    for (name, value) in settings {
        let (value, anchor) = value.split_once(',').unwrap_or((value, ""));
        match name {
            "line" => line = Some((value, anchor)),
            "position" => position = percent(value),
            "align" => align = value,
            "vertical" => return look,
            _ => {}
        }
    }
    // `as` on a cue's lines, which MAX_SRT_BYTES bounds.
    let height = lines.max(1) as f32 * DRAWN_LINE;
    let top = line.and_then(|(value, anchor)| {
        if let Some(at) = percent(value) {
            return Some(match anchor {
                "center" => at - height / 2.0,
                "end" => at - height,
                _ => at,
            });
        }
        let number = value
            .parse::<f32>()
            .ok()
            .filter(|number| number.is_finite())?;
        Some(if number < 0.0 {
            100.0 + (number + 1.0) * WEBVTT_LINE - height
        } else {
            number * WEBVTT_LINE
        })
    });
    if let Some(top) = top {
        // Between the margins that a subtitle keeps to (`render_cue_styled`).
        let margin = BOTTOM_MARGIN * 100.0;
        let room = (100.0 - 2.0 * margin - height).max(1.0);
        let place = ((top - margin) / room * 100.0).round().clamp(0.0, 100.0);
        // What is all but at the top or the bottom is meant to be there. `as` on 0 to 100.
        look.align = match place as u8 {
            0..=5 => Some(0),
            95.. => None,
            place => Some(place),
        };
    }
    let (default, side) = match align {
        "start" | "left" => (0.0, SubtitleJustify::Left),
        "end" | "right" => (100.0, SubtitleJustify::Right),
        _ => (50.0, SubtitleJustify::Center),
    };
    let position = position.unwrap_or(default);
    look.justify = match side {
        SubtitleJustify::Left | SubtitleJustify::Center if position <= 33.0 => {
            Some(SubtitleJustify::Left)
        }
        SubtitleJustify::Right | SubtitleJustify::Center if position >= 67.0 => {
            Some(SubtitleJustify::Right)
        }
        _ => None,
    };
    look
}

/// How much of the picture's height a line of a subtitle takes, in percent ([`FONT_DIVISOR`], with its leading), and
/// how much a line of WebVTT's `line:` does (its letters are 5 % high).
const DRAWN_LINE: f32 = 7.0;
/// See [`DRAWN_LINE`].
const WEBVTT_LINE: f32 = 6.0;

/// `12.5%` as a number from 0 to 100.
fn percent(text: &str) -> Option<f32> {
    let number = text.strip_suffix('%')?.parse::<f32>().ok()?;
    (0.0..=100.0).contains(&number).then_some(number)
}

/// M6.834: the ASS alignment that puts a subtitle where `look` does when it is written in front of its text, as
/// [`override_look`] reads it: the nearest of top, middle and bottom. Nothing for the bottom in the middle.
pub(crate) fn place_tag(look: &disccraft_project::CueLook) -> String {
    use disccraft_project::SubtitleJustify;
    let row = match look.align {
        Some(0..=33) => 7,
        Some(34..=66) => 4,
        _ => 1,
    };
    let column = match look.justify {
        Some(SubtitleJustify::Left) => 0,
        None | Some(SubtitleJustify::Center) => 1,
        Some(SubtitleJustify::Right) => 2,
    };
    match row + column {
        2 => String::new(),
        pad => format!("{{\\an{pad}}}"),
    }
}

/// The place a subtitle's first ASS alignment gives it: `\an1` to `\an9` as on a number pad (7 to 9 at the top,
/// 1, 4 and 7 from the left), or the older `\a` (1 to 3 at the bottom, 5 to 7 at the top, 9 to 11 in the middle).
/// `{\an8}` is how SRT files keep a line off a sign or a name at the bottom of the picture.
pub(crate) fn override_look(lines: &[&str]) -> disccraft_project::CueLook {
    use disccraft_project::SubtitleJustify;
    let mut look = disccraft_project::CueLook::default();
    for line in lines {
        let mut rest = *line;
        while let Some(block) = next_override(rest) {
            let tags = rest.get(block.clone()).unwrap_or_default();
            rest = rest.get(block.end..).unwrap_or_default();
            let place = tags.trim_end_matches('}').split('\\').find_map(|tag| {
                // The column (0 left, 1 centre, 2 right) and the place from the top, in percent.
                if let Some(pad) = tag.strip_prefix("an") {
                    let pad = pad
                        .trim()
                        .parse::<u8>()
                        .ok()
                        .filter(|n| (1..=9).contains(n))?;
                    return Some(((pad - 1) % 3, [100, 50, 0].get(usize::from((pad - 1) / 3))?));
                }
                let old = tag.strip_prefix('a')?.trim().parse::<u8>().ok()?;
                let place = match old {
                    1..=3 => &100,
                    5..=7 => &0,
                    9..=11 => &50,
                    _ => return None,
                };
                Some(((old - 1) % 4, place))
            });
            if let Some((column, align)) = place {
                look.align = Some(*align).filter(|align| *align != 100);
                look.justify = match column {
                    0 => Some(SubtitleJustify::Left),
                    2 => Some(SubtitleJustify::Right),
                    _ => None,
                };
                return look;
            }
        }
    }
    look
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BBox {
    x: u16,
    y: u16,
    width: u16,
    height: u16,
}

#[derive(Default)]
struct BBoxBuilder {
    min_x: Option<i64>,
    min_y: Option<i64>,
    max_x: Option<i64>,
    max_y: Option<i64>,
}

impl BBoxBuilder {
    fn add_rect(&mut self, x0: i64, y0: i64, x1: i64, y1: i64, frame_w: i64, frame_h: i64) {
        if frame_w <= 0 || frame_h <= 0 {
            return;
        }

        if x1 < 0 || y1 < 0 || x0 >= frame_w || y0 >= frame_h {
            return;
        }

        let x0 = x0.max(0);
        let y0 = y0.max(0);
        let x1 = x1.min(frame_w - 1);
        let y1 = y1.min(frame_h - 1);

        if x0 > x1 || y0 > y1 {
            return;
        }

        self.min_x = Some(self.min_x.map_or(x0, |v| v.min(x0)));
        self.min_y = Some(self.min_y.map_or(y0, |v| v.min(y0)));
        self.max_x = Some(self.max_x.map_or(x1, |v| v.max(x1)));
        self.max_y = Some(self.max_y.map_or(y1, |v| v.max(y1)));
    }

    fn finish(self, frame_height: u16) -> Result<BBox, MenuError> {
        let (min_x, min_y, max_x, max_y) = match (self.min_x, self.min_y, self.max_x, self.max_y) {
            (Some(min_x), Some(min_y), Some(max_x), Some(max_y)) => (min_x, min_y, max_x, max_y),
            _ => return Err(MenuError::Invalid("cue is outside the frame".to_string())),
        };

        let Some(width) = max_x.checked_sub(min_x).and_then(|n| n.checked_add(1)) else {
            return Err(MenuError::Invalid(
                "cue bounding box is invalid".to_string(),
            ));
        };

        let Some(height) = max_y.checked_sub(min_y).and_then(|n| n.checked_add(1)) else {
            return Err(MenuError::Invalid(
                "cue bounding box is invalid".to_string(),
            ));
        };

        let x = u16::try_from(min_x)
            .map_err(|_| MenuError::Invalid("cue bounding box is too wide".to_string()))?;
        let y = u16::try_from(min_y)
            .map_err(|_| MenuError::Invalid("cue bounding box is too tall".to_string()))?;
        let width = u16::try_from(width)
            .map_err(|_| MenuError::Invalid("cue bounding box is too wide".to_string()))?;
        let height = u16::try_from(height)
            .map_err(|_| MenuError::Invalid("cue bounding box is too tall".to_string()))?;

        let (mut y, mut height) = make_even_height(y, height, frame_height);
        height = height.min(frame_height);
        y = y.min(frame_height.saturating_sub(height));

        if height % 2 == 1 {
            if height > 1 {
                height -= 1;
            } else if frame_height >= 2 {
                height = 2;
                y = 0;
            } else {
                height = 0;
            }
        }

        y = y.min(frame_height.saturating_sub(height));

        if width == 0 || height == 0 {
            return Err(MenuError::Invalid("cue bounding box is empty".to_string()));
        }

        Ok(BBox {
            x,
            y,
            width,
            height,
        })
    }
}

fn make_even_height(y: u16, height: u16, frame_height: u16) -> (u16, u16) {
    if height.is_multiple_of(2) {
        return (y, height);
    }

    let bottom = y.saturating_add(height);

    if bottom < frame_height {
        return (y, height.saturating_add(1));
    }

    if y > 0 {
        return (y.saturating_sub(1), height.saturating_add(1));
    }

    if height > 1 {
        return (y, height.saturating_sub(1));
    }

    if frame_height >= 2 {
        return (0, 2);
    }

    (y, height)
}

fn bounding_box(
    mask: &Mask,
    mask_x: i32,
    mask_y: i32,
    (frame_width, frame_height): (u16, u16),
    radius: i64,
) -> Result<BBox, MenuError> {
    if frame_width == 0 || frame_height == 0 {
        return Err(MenuError::Invalid(
            "frame dimensions must be non-zero".to_string(),
        ));
    }

    if mask.w == 0 || mask.h == 0 {
        return Err(MenuError::Invalid("cue produced no pixels".to_string()));
    }

    let frame_w_i = i64::from(frame_width);
    let frame_h_i = i64::from(frame_height);
    let mut builder = BBoxBuilder::default();

    for y in 0..mask.h {
        for x in 0..mask.w {
            let Some(alpha) = alpha_at(mask, x, y) else {
                continue;
            };

            if alpha < FILL_THRESHOLD {
                continue;
            }

            let Some(x_i) = i64::try_from(x).ok() else {
                continue;
            };
            let Some(y_i) = i64::try_from(y).ok() else {
                continue;
            };

            let Some(dx) = i64::from(mask_x).checked_add(x_i) else {
                continue;
            };
            let Some(dy) = i64::from(mask_y).checked_add(y_i) else {
                continue;
            };

            let Some(x0) = dx.checked_sub(radius) else {
                continue;
            };
            let Some(x1) = dx.checked_add(radius) else {
                continue;
            };
            let Some(y0) = dy.checked_sub(radius) else {
                continue;
            };
            let Some(y1) = dy.checked_add(radius) else {
                continue;
            };

            builder.add_rect(x0, y0, x1, y1, frame_w_i, frame_h_i);
        }
    }

    builder.finish(frame_height)
}

/// What an outline covers around a pixel of the letters: for each line up or down from it (the first: its own), how
/// many pixels to the left and to the right.
#[derive(Debug, PartialEq, Eq)]
struct Outline(Vec<i64>);

impl Outline {
    /// The outline that is `pixels` wide in an SD frame, for a frame of `lines` lines.
    ///
    /// M6.831: it was as many pixels wide in every frame, so the outline of an HD disc's subtitles was less than half
    /// as wide as an SD one's beside its letters, which are as large a part of the frame on both. At the widths of an
    /// HD frame the square an SD one is drawn with would show at the letters' corners: a disc is taken.
    fn new(pixels: u8, lines: u16) -> Self {
        let pixels = pixels.min(MAX_OUTLINE);
        let (given, most) = SD_LINES;
        if pixels == 0 || lines <= most {
            return Self(vec![i64::from(pixels); usize::from(pixels) + 1]);
        }
        // Half a pixel more: the middle of the pixel that the edge of the outline runs through.
        let radius = f64::from(pixels) * f64::from(lines) / f64::from(given) + 0.5;
        // `as` on what is below a few hundred, as a frame's height is a `u16`.
        Self(
            (0..=radius as u32)
                .map(|up| (radius * radius - f64::from(up * up)).max(0.0).sqrt() as i64)
                .collect(),
        )
    }

    /// The widest that it stands out, the same on every side.
    fn radius(&self) -> i64 {
        self.0.first().copied().unwrap_or(0)
    }
}

/// Where the letters of a mask are solid enough to have an outline, counted up along each line, so that a stretch of a
/// line is looked through at once.
struct Solid<'a> {
    mask: &'a Mask,
    /// For each line its `w + 1` counts: how many such pixels come before each.
    before: Vec<u32>,
}

impl<'a> Solid<'a> {
    fn new(mask: &'a Mask) -> Self {
        let mut before = Vec::with_capacity((mask.w + 1) * mask.h);
        for y in 0..mask.h {
            let mut count = 0u32;
            before.push(count);
            for x in 0..mask.w {
                count += u32::from(alpha_at(mask, x, y).is_some_and(|a| a >= FILL_THRESHOLD));
                before.push(count);
            }
        }
        Self { mask, before }
    }

    /// Whether `outline` reaches the pixel at `(x, y)` of the mask (either may be outside it) from one of the letters'.
    fn reaches(&self, (x, y): (i64, i64), outline: &Outline) -> bool {
        let inside = |at: i64, size: usize| usize::try_from(at.max(0)).unwrap_or(size).min(size);
        (0i64..).zip(&outline.0).any(|(up, across)| {
            let from = inside(x.saturating_sub(*across), self.mask.w);
            let to = inside(x.saturating_add(*across).saturating_add(1), self.mask.w);
            [y.saturating_sub(up), y.saturating_add(up)]
                .into_iter()
                .filter_map(|line| usize::try_from(line).ok())
                .filter(|line| *line < self.mask.h)
                .any(|line| {
                    let count = |at: usize| self.before.get(line * (self.mask.w + 1) + at);
                    count(from) < count(to)
                })
        })
    }
}

fn rasterize_pixels(
    mask: &Mask,
    mask_x: i32,
    mask_y: i32,
    bbox: &BBox,
    outline: &Outline,
) -> Result<Vec<u8>, MenuError> {
    let width = usize::from(bbox.width);
    let height = usize::from(bbox.height);

    let len = width
        .checked_mul(height)
        .ok_or_else(|| MenuError::Invalid("cue bitmap is too large".to_string()))?;

    let mut pixels = vec![TRANSPARENT; len];
    let solid = Solid::new(mask);

    for py in 0..height {
        for px in 0..width {
            let Some(out_idx) = py.checked_mul(width).and_then(|n| n.checked_add(px)) else {
                continue;
            };

            let Some(px_i) = i64::try_from(px).ok() else {
                continue;
            };
            let Some(py_i) = i64::try_from(py).ok() else {
                continue;
            };

            let Some(dx) = px_i.checked_add(i64::from(bbox.x)) else {
                continue;
            };
            let Some(dy) = py_i.checked_add(i64::from(bbox.y)) else {
                continue;
            };

            let value = if fill_at_device(mask, mask_x, mask_y, dx, dy) {
                FILL
            } else if partly_covered(mask, (mask_x, mask_y), dx, dy) {
                ANTIALIAS
            } else if outline.radius() > 0
                && solid.reaches((dx - i64::from(mask_x), dy - i64::from(mask_y)), outline)
            {
                OUTLINE
            } else {
                TRANSPARENT
            };

            if value != TRANSPARENT
                && let Some(slot) = pixels.get_mut(out_idx)
            {
                *slot = value;
            }
        }
    }

    Ok(pixels)
}

/// Whether the letters cover the device pixel in part: less than a fill pixel, enough to show.
fn partly_covered(mask: &Mask, (mask_x, mask_y): (i32, i32), dx: i64, dy: i64) -> bool {
    let at = |device: i64, origin: i32| {
        device
            .checked_sub(i64::from(origin))
            .and_then(|value| usize::try_from(value).ok())
    };
    let (Some(mx), Some(my)) = (at(dx, mask_x), at(dy, mask_y)) else {
        return false;
    };
    alpha_at(mask, mx, my).is_some_and(|a| (ANTIALIAS_THRESHOLD..FILL_THRESHOLD).contains(&a))
}

fn fill_at_device(mask: &Mask, mask_x: i32, mask_y: i32, dx: i64, dy: i64) -> bool {
    let Some(mx) = dx.checked_sub(i64::from(mask_x)) else {
        return false;
    };
    let Some(my) = dy.checked_sub(i64::from(mask_y)) else {
        return false;
    };

    if mx < 0 || my < 0 {
        return false;
    }

    let Some(mx) = usize::try_from(mx).ok() else {
        return false;
    };
    let Some(my) = usize::try_from(my).ok() else {
        return false;
    };

    alpha_at(mask, mx, my).is_some_and(|a| a >= FILL_THRESHOLD)
}

fn alpha_at(mask: &Mask, x: usize, y: usize) -> Option<f32> {
    let idx = y.checked_mul(mask.w)?.checked_add(x)?;
    mask.a.get(idx).copied()
}

#[cfg(test)]
mod tests {
    use super::{parse_srt, render_cue, tick_from_ms};
    use disccraft_project::Tick;
    use std::error::Error;

    thread_local! {
        /// How many subtitles this thread laid out.
        pub(super) static LAID_OUT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    /// M6.1011: the project check asks of every subtitle after every edit whether it fits; a text is laid out for it
    /// once for each frame, and the answers stay what they are.
    #[test]
    fn a_text_is_laid_out_once_for_the_check() {
        use super::{characters_without_a_font, cue_overflows, missing_characters, overflows};
        let wide = "M".repeat(200);
        let high = ["line"; 30].join("\n");
        let texts = [
            "One line",
            "Two\nlines",
            "",
            &wide,
            &high,
            "\u{f0000}\u{f0001}",
        ];
        let ask = |height| texts.map(|text| cue_overflows(text, 720, height));
        for height in [480, 576] {
            let looked = texts.map(|text| overflows(text, 720, height));
            assert!(looked[3] && looked[4] && !looked[0] && !looked[1] && !looked[2]);
            assert_eq!(ask(height), looked);
            LAID_OUT.with(|count| count.set(0));
            assert_eq!(ask(height), looked);
            assert_eq!(LAID_OUT.with(std::cell::Cell::get), 0);
        }
        for text in texts {
            let missing = missing_characters(text);
            assert_eq!(characters_without_a_font(text), missing);
            assert_eq!(characters_without_a_font(text), missing);
        }
    }

    #[test]
    fn parse_srt_accepts_common_input() -> Result<(), Box<dyn Error>> {
        let srt = "\u{feff}1\r\n00:01:02,345 --> 00:01:03,000\r\n<i>Hello</i>\r\n\r\n00:01:04,000 --> 00:01:05,000\r\n<b>世界</b>\r\n\r\n3\r\n00:01:06,000 --> 00:01:07,000 extra\r\n<font color=\"red\">Third</font>\r\n";
        let cues = parse_srt(srt)?;

        assert_eq!(cues.len(), 3);

        let first = cues.first().ok_or("missing first cue")?;
        let expected = tick_from_ms(62_345).ok_or("tick overflow")?;
        assert_eq!(first.start, expected);
        assert_eq!(first.text, "Hello");

        let second = cues.get(1).ok_or("missing second cue")?;
        assert_eq!(second.text, "世界");

        let third = cues.get(2).ok_or("missing third cue")?;
        assert_eq!(third.text, "Third");

        Ok(())
    }

    #[test]
    fn parse_srt_rejects_malformed_timing() -> Result<(), Box<dyn Error>> {
        let srt = "1\r\n00:01:02,345 --> 00:01:03,000\r\nHello\r\n\r\n2\r\n00:01:xx --> later\r\nText\r\n";
        let err = parse_srt(srt).err().ok_or("expected error")?;
        assert!(err.to_string().contains("block 2"));
        // A file with no cue before its first lines is no subtitle file.
        assert!(parse_srt("just some text\r\n\r\nmore text\r\n").is_err());

        Ok(())
    }

    /// M6.749: lines that are no cue's own are the text of the cue before them (as ffmpeg and VLC read them): text
    /// after an empty line inside a cue, a block whose timing line is missing, and lines above a cue's number. The
    /// whole file was refused. A cue whose first line is empty takes the text after it.
    #[test]
    fn stray_lines_join_the_cue_before_them() -> Result<(), Box<dyn Error>> {
        let srt = "1\n00:00:01,000 --> 00:00:02,000\nfirst line\n\nafter an empty line\n\n\
                   2\n00:00:03,000 --> 00:00:04,000\nsecond\n\n2b\nno timing\n\n\
                   stray line\n3\n00:00:05,000 --> 00:00:06,000\n\n<i>third</i>\n\n\
                   4\n00:00:07,000 --> 00:00:07,000\nno length\n\ngone with it\n";
        let cues = parse_srt(srt)?;
        let read: Vec<(Tick, &str)> = cues
            .iter()
            .map(|cue| (cue.start, cue.text.as_str()))
            .collect();
        let at = |ms: u64| tick_from_ms(ms).ok_or("tick overflow");
        assert_eq!(
            read,
            [
                (at(1000)?, "first line\nafter an empty line"),
                (at(3000)?, "second\n2b\nno timing\nstray line"),
                (at(5000)?, "third"),
            ]
        );
        Ok(())
    }

    #[test]
    fn render_cue_basic() -> Result<(), Box<dyn Error>> {
        let rendered = render_cue("Hello\n世界", 720, 480)?;

        assert!(rendered.width > 0);
        assert!(rendered.height > 0);
        assert_eq!(rendered.height % 2, 0);

        assert!(rendered.pixels.contains(&1));
        assert!(rendered.pixels.contains(&2));

        let x = usize::from(rendered.x);
        let y = usize::from(rendered.y);
        let w = usize::from(rendered.width);
        let h = usize::from(rendered.height);

        assert!(x + w <= 720);
        assert!(y + h <= 480);
        assert!(y >= 240);

        let expected_len = w.checked_mul(h).ok_or("overflow")?;
        assert_eq!(rendered.pixels.len(), expected_len);

        Ok(())
    }

    #[test]
    fn render_cue_rejects_empty_text() -> Result<(), Box<dyn Error>> {
        assert!(render_cue("", 720, 480).is_err());
        Ok(())
    }
}

#[cfg(test)]
mod reading_tests {
    use super::{Cue, parse_srt};
    use disccraft_project::{CueLook, SubtitleJustify, Tick};

    /// The cues as their start and end in milliseconds and their text.
    fn read(text: &str) -> Vec<(i64, i64, String)> {
        parse_srt(text)
            .unwrap()
            .iter()
            .map(|cue| {
                (
                    cue.start.0 / 254_016_000,
                    cue.end.0 / 254_016_000,
                    cue.text.clone(),
                )
            })
            .collect()
    }

    /// M6.808: one time like these refused the whole file ("malformed timing line").
    #[test]
    fn careless_times_are_read() {
        let file = "1\n00:00:01 --> 00:00:02\nno fraction\n\n\
                    2\n00: 00: 03, 000 --> 00: 00: 04, 500\nspaces\n\n\
                    3\n-00:00:01,500 --> 00:00:00,500\nbefore the start\n\n\
                    4\n-00:00:05,000 --> -00:00:04,000\nnever seen\n\n\
                    5\n00:00:05,000 --> 00:00:06,000 X1:100 X2:200 Y1:10 Y2:20\na box\n";
        assert_eq!(
            read(file),
            [
                (0, 500, "before the start".to_owned()),
                (1000, 2000, "no fraction".to_owned()),
                (3000, 4500, "spaces".to_owned()),
                (5000, 6000, "a box".to_owned()),
            ]
        );
        assert!(parse_srt("1\n00:00:01,000 --> later\ntext\n").is_err());
        assert!(parse_srt("1\n- --> 00:00:01,000\ntext\n").is_err());
    }

    /// M6.808: the number and the times of a cue that follows without an empty line were shown as text.
    #[test]
    fn cues_without_an_empty_line_between_them_are_parted() {
        let file = "1\n00:00:01,000 --> 00:00:02,000\nfirst\n2\n00:00:03,000 --> 00:00:04,000\nsecond\n10\n\
                    00:00:05,000 --> 00:00:06,000\nthird --> arrow\n";
        let cues = [
            (1000, 2000, "first".to_owned()),
            (3000, 4000, "second".to_owned()),
            (5000, 6000, "third --> arrow".to_owned()),
        ];
        assert_eq!(read(file), cues);
        // Old Macintosh line ends: the file was refused.
        assert_eq!(read(&file.replace('\n', "\r")), cues);
    }

    /// M6.834: a WebVTT cue's `line:` and `position:` were not read, so a line kept off a name at the bottom of the
    /// picture lay over it. Where nothing is set, and at the usual place, a cue has no look of its own.
    #[test]
    fn webvtt_settings_place_a_subtitle() {
        let look = |settings: &str, text: &str| {
            let file = format!("WEBVTT\n\n00:01.000 --> 00:02.000{settings}\n{text}\n");
            let cue = crate::subtitle_file::parse_vtt(&file).unwrap().remove(0);
            (cue.look.align, cue.look.justify)
        };
        let (left, right) = (Some(SubtitleJustify::Left), Some(SubtitleJustify::Right));
        for (settings, align, justify) in [
            ("", None, None),
            (" line:0", Some(0), None),
            (" line:10%", Some(0), None),
            (" line:5% position:50% align:center size:80%", Some(0), None),
            (" line:-1", None, None),
            (" line:15", None, None),
            (" line:90%", None, None),
            (" line:84.66%,start", None, None),
            (" line:50%,center", Some(50), None),
            (" line:auto align:middle", None, None),
            (" align:start position:0%", None, left),
            (" align:left", None, left),
            (" position:20%", None, left),
            (" align:start position:50%", None, None),
            (" align:end line:0%", Some(0), right),
            (" vertical:rl line:0", None, None),
            // Not settings, or not ones a cue can have.
            (" line: line:x line:-200% position:NaN% align:", None, None),
            (" line:1e9", None, None),
            (" line:-1e9", Some(0), None),
            (" X1:100 X2:200", None, None),
        ] {
            assert_eq!(look(settings, "x"), (align, justify), "{settings}");
        }
        // Two lines from the same place reach further down.
        assert_eq!(look(" line:78%", "one").0, Some(91));
        assert_eq!(look(" line:78%", "one\ntwo").0, None);
        // An alignment in the text itself counts.
        assert_eq!(look(" line:90%", "{\\an8}x").0, Some(0));
    }

    /// M6.834: an exported subtitle keeps its place, as near as an SRT can say it, and reads back with it.
    #[test]
    fn a_place_goes_out_and_comes_back_in_an_srt() {
        let cue = |align: Option<u8>, justify| Cue {
            start: Tick(0),
            end: Tick(254_016_000_000),
            text: "one\ntwo".to_owned(),
            look: CueLook {
                align,
                justify,
                ..CueLook::default()
            },
            image: None,
        };
        let rows = [(None, 1), (Some(50), 4), (Some(0), 7)];
        let columns = [
            (Some(SubtitleJustify::Left), 0),
            (None, 1),
            (Some(SubtitleJustify::Right), 2),
        ];
        for (align, row) in rows {
            for (justify, column) in columns {
                let cue = cue(align, justify);
                let written = crate::subtitle_file::write_srt(std::slice::from_ref(&cue));
                let tag = format!("{{\\an{}}}one\r\ntwo", row + column);
                let plain = written.contains("\r\none\r\ntwo");
                assert!(
                    written.contains(&tag) || (row + column == 2 && plain),
                    "{written}"
                );
                assert_eq!(parse_srt(&written).unwrap(), [cue]);
            }
        }
        // What lies between takes the nearest of the three.
        for (align, tag) in [(20, "{\\an8}one"), (40, "{\\an5}one"), (90, "\r\none")] {
            let written = crate::subtitle_file::write_srt(&[cue(Some(align), None)]);
            assert!(written.contains(tag), "{written}");
        }
        let centred = cue(Some(100), Some(SubtitleJustify::Center));
        assert!(!crate::subtitle_file::write_srt(&[centred]).contains('{'));
    }

    /// M6.808: the override blocks of ASS came out as text; `{\an8}` puts the subtitle at the top.
    #[test]
    fn ass_overrides_in_an_srt_are_not_text() {
        let cue = |text: &str| -> Cue {
            let file = format!("1\n00:00:01,000 --> 00:00:02,000\n{text}\n");
            parse_srt(&file).unwrap().remove(0)
        };
        let top = cue("{\\an8}At the <i>top</i>\n{\\i1}second{\\i0} <s>line</s>");
        assert_eq!(top.text, "At the top\nsecond line");
        assert_eq!((top.look.align, top.look.justify), (Some(0), None));
        let left = cue("{\\fs20\\an4}x");
        assert_eq!(
            (left.look.align, left.look.justify),
            (Some(50), Some(SubtitleJustify::Left))
        );
        assert_eq!(cue("{\\a7}x").look.align, Some(0));
        assert_eq!(cue("{\\an2}x").look, CueLook::default());
        assert_eq!(cue("{\\alpha&H80&}x").look, CueLook::default());
        // What is no formatting stays, and a `<br>` is a line break.
        assert_eq!(
            cue("{note} <laughs> 1 < 2 {\\oops").text,
            "{note} <laughs> 1 < 2 {\\oops"
        );
        assert_eq!(cue("I <3 you").text, "I <3 you");
        assert_eq!(cue("one<br>two<br />three").text, "one\ntwo\nthree");
    }
}

#[cfg(test)]
mod text_tests {
    use super::{
        Cue, CueStyle, characters_without_a_font, cue_shows, drawn_text, fonts_for, has_ink,
        lay_out, other_faces, render_cue, render_cue_styled, text_shows,
    };
    use disccraft_project::{CueLook, SubtitleJustify, Tick};
    use filmcraft_text::Align;

    /// M6.807: a long line is broken at the title-safe width (it ran from edge to edge of the frame, and out of it
    /// when it was set to the left or the right).
    #[test]
    fn long_lines_stay_in_the_title_safe_area() {
        let english = "This is a fairly long subtitle line that somebody wrote on one line without a break in it";
        let japanese = "これは一行に書かれた、とても長い日本語の字幕で、どこにも改行が入っていないのでテレビの画面からはみ出す";
        for (width, height) in [(720, 480), (720, 576), (1920, 1080)] {
            for text in [english, japanese] {
                for horizontal in SubtitleJustify::ALL {
                    let bitmap = render_cue_styled(
                        text,
                        width,
                        height,
                        CueStyle {
                            horizontal,
                            ..CueStyle::default()
                        },
                    )
                    .unwrap();
                    // The outline may stand out by its width: two pixels, five in 1080 lines.
                    let out = 1 + height / 216;
                    let (left, right) = (bitmap.x, bitmap.x + bitmap.width);
                    assert!(
                        left + out >= width / 10 && right <= width - width / 10 + out,
                        "{horizontal:?} {left}..{right} of {width}"
                    );
                }
            }
        }
        // A short line is where it was: in the middle.
        let short = render_cue("Short", 720, 480).unwrap();
        let middle = short.x + short.width / 2;
        assert!((355..=365).contains(&middle), "{middle}");
    }

    /// M6.835: a character that only a font of the text engine has (an old Slavic letter) is drawn in it, and is not
    /// named as missing. One that no font has is.
    #[test]
    fn characters_the_engine_draws_by_itself_are_not_named() {
        let drawn = |text: &str| {
            let laid = lay_out(text, Align::Center, 720, 480);
            !laid.glyphs.iter().any(|glyph| glyph.id == 0)
        };
        assert!(drawn("a\u{1c80}") && !drawn("a\u{f0000}"));
        assert!(super::characters_without_a_font("a\u{1c80}").is_empty());
        assert_eq!(
            super::characters_without_a_font("a\u{f0000}"),
            ['\u{f0000}']
        );
    }

    /// M6.807: characters the Japanese family lacks are drawn in a family of the computer that has them.
    #[test]
    fn other_scripts_are_not_drawn_as_boxes() {
        let mut tried = 0;
        for text in [
            "مرحبا بالعالم",
            "שלום עולם",
            "สวัสดีชาวโลก",
            "नमस्ते दुनिया",
            "안녕하세요 세계",
            "简体中文这样写",
            "Tiếng Việt",
            "日本語と한국어と😀",
            "I ❤\u{fe0f} you 😀",
        ] {
            let text = drawn_text(text);
            // Only with the fonts for it: a build server may have none.
            if !text
                .chars()
                .filter(|c| has_ink(*c))
                .all(|c| other_faces().iter().any(|(_, face)| face.has_char(c)))
            {
                continue;
            }
            tried += 1;
            let layout = lay_out(&text, Align::Center, 720, 480);
            assert!(!layout.glyphs.is_empty());
            // Glyph 0 of a font is the box it draws for a character it does not have.
            assert!(
                layout.glyphs.iter().all(|glyph| glyph.id != 0),
                "{text}: {:?}",
                (fonts_for(&text).0.0, fonts_for(&text).1)
            );
        }
        if cfg!(windows) {
            assert!(tried > 0, "no font for any of the texts");
        }
        // Characters that no font has (private use ones here) are found, each once.
        if cfg!(windows) {
            assert!(
                characters_without_a_font("日本語 English 한국어 <i>¿</i> \u{200b}").is_empty()
            );
            assert_eq!(
                characters_without_a_font("a\u{f0000}b\u{f0000}\u{e0fff}\u{10fffd}"),
                ['\u{f0000}', '\u{10fffd}']
            );
        }
        // Japanese and English text keeps its family.
        assert!(fonts_for("日本語の字幕 English ABC 123").1.is_empty());
    }

    /// M6.807: a subtitle of nothing but invisible characters stopped the build ("cue is outside the frame").
    #[test]
    fn text_without_a_visible_character_is_not_shown() {
        let cue = |text: &str| Cue {
            start: Tick(0),
            end: Tick(1),
            text: text.to_owned(),
            look: CueLook::default(),
            image: None,
        };
        for text in [
            "",
            " \u{3000}\n",
            "\u{200b}",
            "\u{200e}\u{feff}",
            "<i></i>",
            "\u{2800}",
        ] {
            assert!(!text_shows(text) && !cue_shows(&cue(text)), "{text:?}");
        }
        for text in ["a", "<i>.</i>", "\u{200e}-", "♪", "<laughs>"] {
            assert!(text_shows(text) && cue_shows(&cue(text)), "{text:?}");
            assert!(render_cue(text, 720, 480).is_ok(), "{text:?}");
        }
    }
}

#[cfg(test)]
mod style_tests {
    use super::{
        ANTIALIAS, CueStyle, FILL, Mask, OUTLINE, Outline, bounding_box, characters_without_a_font,
        cue_overflows, rasterize_pixels, render_cue, render_cue_styled,
    };

    fn outlined(text: &str, (width, height): (u16, u16), outline: u8) -> super::CueBitmap {
        let style = CueStyle {
            outline,
            ..CueStyle::default()
        };
        render_cue_styled(text, width, height, style).unwrap()
    }

    /// M6.831: an HD disc's outlines are as wide beside their letters as an SD one's (they had the same two pixels
    /// beside letters 2.25 times as large).
    #[test]
    fn an_outline_is_as_wide_beside_its_letters_in_every_frame() {
        for text in ["Hello, world", "字幕の見本です"] {
            // (A Linux without a Japanese font draws boxes, as thin as they come.)
            if !characters_without_a_font(text).is_empty() {
                continue;
            }
            for outline in 1..=4 {
                // How much of the letters and their outlines is outline.
                let part = |frame| {
                    let drawn = outlined(text, frame, outline);
                    let shown = drawn.pixels.iter().filter(|pixel| **pixel != 0).count();
                    let black = drawn
                        .pixels
                        .iter()
                        .filter(|pixel| **pixel == OUTLINE)
                        .count();
                    black as f64 / shown as f64
                };
                let sd = (part((720, 480)) + part((720, 576))) / 2.0;
                for frame in [(1280, 720), (1440, 1080), (1920, 1080)] {
                    let wider = part(frame) / sd;
                    // A whole number of pixels: half a pixel either way of the width that is asked.
                    assert!(
                        (0.9..1.25).contains(&wider),
                        "{text} {outline} {frame:?}: {wider}"
                    );
                }
            }
        }
        // How far it stands out of "Hello" on each side, in pixels.
        let out = |frame, outline| {
            (outlined("Hello", frame, outline).width - outlined("Hello", frame, 0).width) / 2
        };
        assert_eq!(
            [1, 2, 3, 4].map(|outline| out((720, 480), outline)),
            [1, 2, 3, 4]
        );
        assert_eq!(
            [1, 2, 3, 4].map(|outline| out((720, 576), outline)),
            [1, 2, 3, 4]
        );
        assert_eq!(
            [1, 2, 3, 4].map(|outline| out((1280, 720), outline)),
            [2, 3, 5, 6]
        );
        assert_eq!(
            [1, 2, 3, 4].map(|outline| out((1920, 1080), outline)),
            [2, 5, 7, 9]
        );
    }

    /// M6.1069: a letter's edge that covers just half of its pixels is filled, and the outline goes around it.
    #[test]
    fn an_edge_of_half_a_pixel_has_its_outline() -> Result<(), Box<dyn std::error::Error>> {
        // A stem two pixels wide whose left one is half covered.
        let mut mask = Mask::new(2, 1);
        mask.a.copy_from_slice(&[0.5, 1.0]);
        let outline = Outline::new(1, 480);
        let drawn = bounding_box(&mask, 10, 10, (720, 480), outline.radius())?;
        assert_eq!((drawn.x, drawn.width), (9, 4));
        assert_eq!((drawn.y, drawn.height), (9, 4), "an even height");
        let pixels = rasterize_pixels(&mask, 10, 10, &drawn, &outline)?;
        assert_eq!(pixels.get(4..8), Some(&[OUTLINE, FILL, FILL, OUTLINE][..]));
        Ok(())
    }

    /// An SD frame's outline is what it was: every pixel in the square around one of the letters'.
    #[test]
    fn an_sd_outline_is_the_square_around_each_pixel() {
        for (text, outline) in [("Hj%", 1), ("字幕", 2), ("Wo", 3), ("i.", 4)] {
            let outline_of = Outline::new(outline, 576);
            assert_eq!(
                outline_of.0,
                vec![i64::from(outline); usize::from(outline) + 1]
            );
            for frame in [(720, 480), (720, 576)] {
                let drawn = outlined(text, frame, outline);
                let bare = outlined(text, frame, 0);
                let reach = usize::from(outline);
                let width = usize::from(drawn.width);
                // Where the letters alone stand in the picture with their outline.
                let left = usize::from(bare.x - drawn.x);
                let top = usize::from(bare.y - drawn.y);
                let letters = |x: usize, y: usize| {
                    let (x, y) = (x.checked_sub(left)?, y.checked_sub(top)?);
                    (x < usize::from(bare.width) && y < usize::from(bare.height)).then(|| {
                        let at = y * usize::from(bare.width) + x;
                        bare.pixels.get(at).copied().unwrap_or(0)
                    })
                };
                for (at, pixel) in drawn.pixels.iter().enumerate() {
                    let (x, y) = (at % width, at / width);
                    let near = (y.saturating_sub(reach)..=y + reach).any(|line| {
                        (x.saturating_sub(reach)..=x + reach)
                            .any(|column| letters(column, line) == Some(1))
                    });
                    match letters(x, y) {
                        Some(letter @ 1..) => assert_eq!(*pixel, letter),
                        // The soft edge of a letter, which the letters' own picture ends before.
                        None if *pixel == ANTIALIAS => {}
                        _ => assert_eq!(*pixel == OUTLINE, near, "{text} {x} {y}"),
                    }
                }
            }
        }
    }

    /// Encore's Stroke and Alignment: the outline's width, and the place from the top (100 % is the bottom).
    /// A line or two fits; a text of many lines is taller than the subtitle area.
    #[test]
    fn many_lines_overflow_the_subtitle_area() {
        assert!(!cue_overflows("Hello", 720, 480));
        assert!(!cue_overflows("Hello\nworld", 720, 480));
        assert!(!cue_overflows("", 720, 480));
        let tall = vec!["line"; 30].join("\n");
        assert!(cue_overflows(&tall, 720, 480));
        // The same words on one line wrap in the title-safe width, and are then too tall as well.
        let long = vec!["word"; 400].join(" ");
        assert!(cue_overflows(&long, 720, 480));
    }

    #[test]
    fn a_cue_takes_its_stroke_and_its_place() -> Result<(), Box<dyn std::error::Error>> {
        let usual = render_cue("Hello", 720, 480)?;
        let same = render_cue_styled("Hello", 720, 480, CueStyle::default())?;
        assert_eq!(usual, same);
        assert!(usual.pixels.contains(&OUTLINE));
        // The letters' half-covered edge pixels are anti-alias pixels: some, far fewer than the fill.
        let count = |value: u8| usual.pixels.iter().filter(|pixel| **pixel == value).count();
        assert!(
            count(ANTIALIAS) > 0 && count(ANTIALIAS) < count(1),
            "{}",
            count(ANTIALIAS)
        );

        let bare = render_cue_styled(
            "Hello",
            720,
            480,
            CueStyle {
                outline: 0,
                vertical: 100,
                horizontal: disccraft_project::SubtitleJustify::Center,
            },
        )?;
        assert!(!bare.pixels.contains(&OUTLINE));
        assert_eq!(bare.width + 4, usual.width);

        let thick = render_cue_styled(
            "Hello",
            720,
            480,
            CueStyle {
                outline: 3,
                vertical: 100,
                horizontal: disccraft_project::SubtitleJustify::Center,
            },
        )?;
        assert_eq!(thick.width, usual.width + 2);

        let top = render_cue_styled(
            "Hello",
            720,
            480,
            CueStyle {
                outline: 2,
                vertical: 0,
                horizontal: disccraft_project::SubtitleJustify::Center,
            },
        )?;
        // The area leaves 8 % at the top and the bottom: the line starts 38 lines down, its ink a little lower.
        assert!((34..=60).contains(&top.y), "{}", top.y);
        assert!(usual.y > 380, "{}", usual.y);
        let middle = render_cue_styled(
            "Hello",
            720,
            480,
            CueStyle {
                outline: 2,
                vertical: 50,
                horizontal: disccraft_project::SubtitleJustify::Center,
            },
        )?;
        assert!(top.y < middle.y && middle.y < usual.y);

        // Left and right: on the title-safe edges (72 and 648 of 720), give or take the outline.
        let side = |horizontal| {
            render_cue_styled(
                "Hello",
                720,
                480,
                CueStyle {
                    outline: 2,
                    vertical: 100,
                    horizontal,
                },
            )
        };
        let left = side(disccraft_project::SubtitleJustify::Left)?;
        let right = side(disccraft_project::SubtitleJustify::Right)?;
        assert!((66..=76).contains(&left.x), "{}", left.x);
        let right_edge = right.x + right.width;
        assert!((644..=654).contains(&right_edge), "{right_edge}");
        assert!(left.x < usual.x && usual.x < right.x);
        Ok(())
    }
}

#[cfg(test)]
mod image_tests {
    use super::{FILL, OUTLINE, TRANSPARENT, guess_image_colors, render_image_cue};
    use disccraft_project::{CueImage, ImageCueColors};
    use std::error::Error;
    use std::path::{Path, PathBuf};

    const BLUE: [u8; 3] = [0, 0, 255];
    const WHITE: [u8; 3] = [255, 255, 255];
    const BLACK: [u8; 3] = [0, 0, 0];

    /// Writes a 40 x 20 picture subtitle: a blue background, a black box (the outline) at columns 9..=30 and rows
    /// 3..=14 with a white box (the fill) inside it, and one red pixel (a colour not mapped) at (35, 17).
    fn write_picture(path: &Path, alpha: u8) -> Result<(), Box<dyn Error>> {
        let mut rgba = Vec::new();
        for y in 0..20_u32 {
            for x in 0..40_u32 {
                let outline = (9..=30).contains(&x) && (3..=14).contains(&y);
                let fill = (10..=29).contains(&x) && (4..=13).contains(&y);
                let (color, opacity) = if fill {
                    (WHITE, 255)
                } else if outline {
                    (BLACK, 255)
                } else if (x, y) == (35, 17) {
                    ([255, 0, 0], 255)
                } else {
                    (BLUE, alpha)
                };
                rgba.extend_from_slice(&color);
                rgba.push(opacity);
            }
        }
        let file = std::fs::File::create(path)?;
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 40, 20);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&rgba)?;
        Ok(())
    }

    fn scratch(name: &str) -> Result<PathBuf, Box<dyn Error>> {
        let dir =
            std::env::temp_dir().join(format!("disccraft-image-cue-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    /// The mapped colours become the fill and the outline, the background and any other colour transparent; the
    /// bitmap is the box around what is drawn, at the picture's place in the frame, with an even height.
    #[test]
    fn a_picture_subtitle_is_drawn_in_its_mapped_colours() -> Result<(), Box<dyn Error>> {
        let dir = scratch("draw")?;
        let path = dir.join("sub.png");
        write_picture(&path, 255)?;
        let colors = guess_image_colors(&path)?;
        // The commonest colour is the background, then the fill, then the outline.
        assert_eq!(
            colors,
            ImageCueColors {
                background: BLUE,
                fill: WHITE,
                outline: BLACK
            }
        );
        let image = CueImage {
            path: path.to_string_lossy().into_owned(),
            area: [100, 400, 700, 470],
            colors,
        };
        let bitmap = render_image_cue(&image, 720, 480)?;
        assert_eq!((bitmap.x, bitmap.y), (109, 403));
        // 12 rows drawn: already even.
        assert_eq!((bitmap.width, bitmap.height), (22, 12));
        let at = |x: usize, y: usize| bitmap.pixels.get(y * 22 + x).copied();
        assert_eq!(at(0, 0), Some(OUTLINE));
        assert_eq!(at(1, 1), Some(FILL));
        assert_eq!(at(21, 11), Some(OUTLINE));
        assert!(!bitmap.pixels.contains(&TRANSPARENT));

        // Cut by the area: only the first 15 columns and 10 rows of the picture are shown; an odd height gets a
        // transparent row.
        let cut = render_image_cue(
            &CueImage {
                area: [0, 0, 15, 10],
                ..image.clone()
            },
            720,
            480,
        )?;
        assert_eq!((cut.x, cut.y, cut.width, cut.height), (9, 3, 6, 8));
        assert_eq!(cut.pixels.get(7 * 6..), Some(&[TRANSPARENT; 6][..]));

        // The red pixel is drawn only when it is mapped; a picture with nothing mapped is refused.
        let red = render_image_cue(
            &CueImage {
                colors: ImageCueColors {
                    outline: [255, 0, 0],
                    ..colors
                },
                ..image.clone()
            },
            720,
            480,
        )?;
        // The black border is not mapped then: the white box and the red pixel make the box.
        assert_eq!((red.x, red.y, red.width, red.height), (110, 404, 26, 14));
        let nothing = CueImage {
            colors: ImageCueColors {
                background: BLUE,
                fill: [0, 255, 0],
                outline: [0, 255, 0],
            },
            ..image.clone()
        };
        assert!(render_image_cue(&nothing, 720, 480).is_err());
        assert!(render_image_cue(&image, 0, 480).is_err());
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// A picture with a transparent background: the commonest opaque colour is the fill, and the background is
    /// one the picture does not use.
    #[test]
    fn a_transparent_picture_takes_its_opaque_colours() -> Result<(), Box<dyn Error>> {
        let dir = scratch("alpha")?;
        let path = dir.join("sub.png");
        write_picture(&path, 0)?;
        let colors = guess_image_colors(&path)?;
        assert_eq!((colors.fill, colors.outline), (WHITE, BLACK));
        assert!(![WHITE, BLACK, [255, 0, 0]].contains(&colors.background));
        let bitmap = render_image_cue(
            &CueImage {
                path: path.to_string_lossy().into_owned(),
                area: [0, 0, 720, 480],
                colors,
            },
            720,
            480,
        )?;
        assert_eq!(
            (bitmap.x, bitmap.y, bitmap.width, bitmap.height),
            (9, 3, 22, 12)
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
