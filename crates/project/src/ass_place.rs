//! M6.834: where an ASS / SSA script puts its subtitles: the alignment of each event's style, or the one that the
//! event's own text sets. From the prose description "Sub Station Alpha v4.00+ Script Format" (the fields of the
//! style lines, `\a`, `\an`, `\pos` and `\move`, and that the first of them in a text counts).

use std::collections::BTreeMap;

/// What a script's header says about places.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AssPlaces {
    /// The alignment of each style, as on a number pad.
    styles: BTreeMap<String, u8>,
    /// The width and the height that the script's coordinates count in (`PlayResX`, `PlayResY`).
    width: Option<f64>,
    height: Option<f64>,
}

/// The alignment at the bottom in the middle, where a subtitle without one stands.
const BOTTOM: u8 = 2;

/// An alignment of SSA's older numbering (1 to 3 from left to right at the bottom, 4 more at the top, 8 more in the
/// middle) as on a number pad.
fn of_old(alignment: u8) -> Option<u8> {
    match alignment {
        1..=3 => Some(alignment),
        5..=7 => Some(alignment + 2),
        9..=11 => Some(alignment - 5),
        _ => None,
    }
}

/// The name of a style as it is looked up: a `*` stands before the default one's in some scripts.
fn style_name(text: &str) -> &str {
    text.trim().trim_start_matches('*')
}

/// Which third of `size` the coordinate `at` is in (0, 1, 2).
fn third(at: f64, size: f64) -> u8 {
    let part = at / size;
    u8::from(part > 1.0 / 3.0) + u8::from(part > 2.0 / 3.0)
}

impl AssPlaces {
    /// Reads a script's header (a whole script will do: its events are passed over).
    #[must_use]
    pub fn of_script(text: &str) -> Self {
        let mut places = Self::default();
        let mut section = String::new();
        // Where the name and the alignment stand in a style line, as the section's Format line says.
        let mut fields: Option<(usize, usize)> = None;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                section = line.to_ascii_lowercase();
                fields = None;
                continue;
            }
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let key = key.trim();
            let number = || value.trim().parse::<f64>().ok().filter(|size| *size >= 1.0);
            if section == "[script info]" {
                if key.eq_ignore_ascii_case("PlayResX") {
                    places.width = number();
                } else if key.eq_ignore_ascii_case("PlayResY") {
                    places.height = number();
                }
                continue;
            }
            if !matches!(&*section, "[v4 styles]" | "[v4+ styles]" | "[v4 styles+]") {
                continue;
            }
            if key.eq_ignore_ascii_case("Format") {
                let field = |name: &str| {
                    let mut names = value.split(',');
                    names.position(|field| field.trim().eq_ignore_ascii_case(name))
                };
                fields = field("Name").zip(field("Alignment"));
            } else if key.eq_ignore_ascii_case("Style")
                && let Some((name, alignment)) = fields
            {
                let values: Vec<&str> = value.split(',').collect();
                let Some((name, alignment)) = values.get(name).zip(values.get(alignment)) else {
                    continue;
                };
                let alignment = alignment.trim().parse::<u8>().ok();
                let alignment = match &*section {
                    "[v4 styles]" => alignment.and_then(of_old),
                    _ => alignment.filter(|pad| (1..=9).contains(pad)),
                };
                if let Some(alignment) = alignment {
                    places.styles.insert(style_name(name).to_owned(), alignment);
                }
            }
        }
        places
    }

    /// The alignment of an event of `style` whose text is `text`, as on a number pad: 1 to 3 at the bottom, 4 to 6 in
    /// the middle and 7 to 9 at the top, from left to right. An event that is put at a point of the picture has that
    /// of the part it stands in.
    #[must_use]
    pub fn alignment(&self, style: &str, text: &str) -> u8 {
        let mut own: Option<u8> = None;
        let mut point: Option<(f64, f64)> = None;
        let mut rest = text;
        while let Some((_, block)) = rest.split_once('{') {
            let Some((tags, behind)) = block.split_once('}') else {
                break;
            };
            rest = behind;
            for tag in tags.split('\\').skip(1) {
                let number = |name: &str| tag.strip_prefix(name)?.trim().parse::<u8>().ok();
                if let Some(pad) = number("an") {
                    own = own.or(Some(pad).filter(|pad| (1..=9).contains(pad)));
                } else if let Some(old) = number("a") {
                    own = own.or(of_old(old));
                } else if let Some(at) = tag
                    .strip_prefix("pos(")
                    .or_else(|| tag.strip_prefix("move("))
                {
                    let mut at = at
                        .split([',', ')'])
                        .map(|part| part.trim().parse::<f64>().ok());
                    let found = at.next().flatten().zip(at.next().flatten());
                    point = point.or(found);
                }
            }
        }
        if let (Some((x, y)), Some(width), Some(height)) = (point, self.width, self.height) {
            return 7 - 3 * third(y, height) + third(x, width);
        }
        let style = self
            .styles
            .get(style_name(style))
            .or_else(|| self.styles.get("Default"));
        own.or(style.copied()).unwrap_or(BOTTOM)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::AssPlaces;

    const SCRIPT: &str = "[Script Info]\r\nScriptType: v4.00+\r\nPlayResX: 1920\r\nPlayResY: 1080\r\n\r\n\
        [V4+ Styles]\r\nFormat: Name, Fontname, Fontsize, Alignment, MarginV\r\n\
        Style: Default,Arial,40,2,20\r\nStyle: Top,Arial,40,8,20\r\nStyle: Left,Arial,40,4,20\r\n\
        Style: Odd,Arial,40,12,20\r\nStyle: Short\r\n\r\n[Events]\r\n\
        Style: Top,Arial,40,1,20\r\n";

    #[test]
    fn an_event_stands_where_its_style_or_its_text_says() {
        let places = AssPlaces::of_script(SCRIPT);
        for (style, text, want) in [
            ("Default", "x", 2),
            ("Top", "x", 8),
            ("Left", "{\\i1}x{\\i0}", 4),
            // One that the script does not have, or whose alignment is none, is the default one.
            ("Other", "x", 2),
            ("Odd", "x", 2),
            ("Top", "{\\fs20\\an1}x{\\an9}", 1),
            ("Top", "{\\a3}x", 3),
            ("Default", "{\\a6}x", 8),
            ("Default", "{\\a10}x", 5),
            ("Top", "{\\alpha&H80&\\an0\\a4}x", 8),
            ("Top", "{note} {\\an", 8),
            // At a point: the part of the picture it is in.
            ("Default", "{\\an5\\pos(960,120)}x", 8),
            ("Top", "{\\pos(100.5, 1000)}x", 1),
            ("Default", "{\\move(1900,500,0,0,0,10)}x", 6),
            ("Top", "{\\pos(x,1)}x", 8),
            ("Top", "{\\pos(-99999999999,1e300)}x", 1),
        ] {
            assert_eq!(places.alignment(style, text), want, "{style} {text}");
        }
        // Without the size of its picture a point says nothing.
        let places = AssPlaces::of_script(&SCRIPT.replace("PlayRes", "Other"));
        assert_eq!(places.alignment("Top", "{\\pos(960,1000)}x"), 8);
        assert_eq!(AssPlaces::of_script("").alignment("Default", "x"), 2);
    }

    /// SSA's styles count in the older way, and the default one has a `*`.
    #[test]
    fn older_styles_have_their_own_numbers() {
        let script = "[V4 Styles]\nFormat: Name, Alignment\nStyle: *Default,6\nStyle: Mid,9\n";
        let places = AssPlaces::of_script(script);
        assert_eq!(places.alignment("*Default", "x"), 8);
        assert_eq!(places.alignment("Default", "x"), 8);
        assert_eq!(places.alignment("Mid", "x"), 4);
        assert_eq!(places.alignment("Mid", "{\\an3}x"), 3);
    }

    #[test]
    fn hostile_scripts_are_read_without_a_panic() {
        let mut script = SCRIPT.as_bytes().to_vec();
        for at in 0..script.len() {
            for byte in [0, b',', b':', b'[', 0xFF] {
                let was = std::mem::replace(&mut script[at], byte);
                let places = AssPlaces::of_script(&String::from_utf8_lossy(&script));
                assert!((1..=9).contains(&places.alignment("Top", "{\\pos(1,2)}")));
                script[at] = was;
            }
        }
    }
}
